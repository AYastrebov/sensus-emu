//! The unit's OS images: found in an eMMC dump, unpacked, and read for what the machine has to know about them.
//!
//! The dump holds Windows CE 7 ROM images outside its partitions, each as LZ4 blocks at steps of 4 MiB. Unpacked,
//! an image is what the boot loader puts at 0x80000000: a table of modules whose code sections lie ready to run.
//! Some other sections are packed page by page with LZX. Nothing here is written back to a dump.
use crate::conf::{err, Res};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::io::{Read, Seek, SeekFrom};

pub const BASE: u32 = 0x8000_0000;
const STRIDE: u64 = 0x40_0000;
/// no image is this large unpacked: more means that blocks of something else were taken for its own
const MOST: usize = 512 << 20;
/// what one module may have of sections, and an image of them in all: a file that names more is not read further
const MOST_SECTIONS: usize = 96;
const MOST_SECTIONS_IN_ALL: usize = 32768;

fn le32(d: &[u8], at: usize) -> Res<u32> {
    at.checked_add(4).and_then(|end| d.get(at..end)).map(|b| u32::from_le_bytes(b.try_into().unwrap())).ok_or_else(|| format!("the image ends before {at:#x}"))
}
fn le16(d: &[u8], at: usize) -> Res<u32> {
    at.checked_add(2).and_then(|end| d.get(at..end)).map(|b| u16::from_le_bytes(b.try_into().unwrap()) as u32).ok_or_else(|| format!("the image ends before {at:#x}"))
}
fn cstr(d: &[u8], at: usize) -> String {
    let rest = d.get(at..).unwrap_or(&[]);
    String::from_utf8_lossy(&rest[..rest.iter().position(|&b| b == 0).unwrap_or(0).min(260)]).into_owned()
}
pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// one LZ4 block, without a frame
pub fn lz4(src: &[u8], want: usize) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(want);
    let mut i = 0;
    let more = |i: &mut usize, n: &mut usize| -> Option<()> {
        loop {
            let b = *src.get(*i)?;
            *i += 1;
            *n += b as usize;
            if b != 255 {
                return Some(());
            }
        }
    };
    while i < src.len() {
        let tag = src[i];
        i += 1;
        let mut lit = (tag >> 4) as usize;
        if lit == 15 {
            more(&mut i, &mut lit)?;
        }
        out.extend_from_slice(src.get(i..i + lit)?);
        i += lit;
        if i >= src.len() {
            break;
        }
        let back = u16::from_le_bytes(src.get(i..i + 2)?.try_into().ok()?) as usize;
        i += 2;
        let mut len = (tag & 15) as usize;
        if len == 15 {
            more(&mut i, &mut len)?;
        }
        len += 4;
        if back == 0 || back > out.len() || out.len() + len > want {
            return None;
        }
        let from = out.len() - back;
        for k in 0..len {
            out.push(out[from + k]);
        }
    }
    (out.len() == want).then_some(out)
}

/// Where the image ends by its own header, once enough of it is unpacked to read that: the header lies
/// anywhere in the image, so it is looked for after each block.
fn header_end(d: &[u8]) -> Option<usize> {
    let hdr = le32(d, 0x44).ok()?.checked_sub(BASE)? as usize;
    if le32(d, hdr.checked_add(8)?).ok()? != BASE {
        return None;
    }
    Some(le32(d, hdr + 12).ok()?.checked_sub(BASE)? as usize)
}

/// An image at `at` in the dump: its blocks one after the other, and how many they were. Each block: u32 (a
/// checksum of unknown kind), u32 unpacked size, u32 packed size with these 12 bytes. It ends where its header
/// says: what follows at the next steps may be blocks of an older, longer image that was written over.
/// Ok(None): nothing there begins like an image. Err: one begins there and cannot be taken.
fn unpack_at(f: &mut std::fs::File, at: u64, len: u64) -> Res<Option<(Vec<u8>, u64)>> {
    let mut out = vec![];
    let (mut p, mut blocks) = (at, 0u64);
    let mut block = vec![0u8; STRIDE as usize];
    let mut whole = None;
    while p + 12 <= len {
        let mut h = [0u8; 12];
        if f.seek(SeekFrom::Start(p)).and_then(|_| f.read_exact(&mut h)).is_err() {
            break;
        }
        let (us, cs) = (u32::from_le_bytes(h[4..8].try_into().unwrap()) as usize, u32::from_le_bytes(h[8..12].try_into().unwrap()) as usize);
        if cs <= 12 || cs as u64 > STRIDE || us == 0 || us > 64 << 20 || p + cs as u64 > len {
            break;
        }
        if f.read_exact(&mut block[..cs - 12]).is_err() {
            break;
        }
        match lz4(&block[..cs - 12], us) {
            Some(_) if out.len() + us > MOST => return err(format!("it unpacks to more than {} MiB without reaching the end its header names", MOST >> 20)),
            Some(d) => out.extend_from_slice(&d),
            None => break,
        }
        blocks += 1;
        if blocks == 1 && (out.len() < 0x48 || &out[0x40..0x44] != b"ECEC") {
            return Ok(None);
        }
        if whole.is_none() {
            whole = header_end(&out);
        }
        if whole.is_some_and(|w| out.len() >= w) {
            break;
        }
        p += STRIDE;
    }
    Ok((!out.is_empty()).then_some((out, blocks)))
}

pub struct Found {
    pub offset: u64,
    pub image: Image,
}

/// Every OS image in a dump, and of each place where one begins and was not taken, why (for the user: "no image"
/// needs a reason). They sit at multiples of 4 MiB, so those places are tried: a few thousand reads.
pub fn find(f: &mut std::fs::File) -> Res<(Vec<Found>, Vec<String>)> {
    let len = f.metadata().map_err(|e| e.to_string())?.len();
    let mut found: Vec<Found> = vec![];
    let mut dropped = vec![];
    let mut at = 0;
    while at + STRIDE <= len {
        let mut h = [0u8; 12];
        f.seek(SeekFrom::Start(at)).map_err(|e| e.to_string())?;
        f.read_exact(&mut h).map_err(|e| e.to_string())?;
        let (us, cs) = (u32::from_le_bytes(h[4..8].try_into().unwrap()) as u64, u32::from_le_bytes(h[8..12].try_into().unwrap()) as u64);
        let inside = found.last().map(|l| at < l.offset + (l.image.packed_blocks * STRIDE)).unwrap_or(false);
        if !inside && cs > 12 && cs <= STRIDE && us > 0x48 && us <= 64 << 20 {
            match unpack_at(f, at, len) {
                Ok(Some((d, blocks))) => match Image::parse(d) {
                    Ok(mut image) => {
                        image.packed_blocks = blocks;
                        found.push(Found { offset: at, image });
                    }
                    Err(e) => dropped.push(format!("an image begins at {at:#x} and is not taken: {e}")),
                },
                Ok(None) => {}
                Err(e) => dropped.push(format!("an image begins at {at:#x} and is not taken: {e}")),
            }
        }
        at += STRIDE;
    }
    Ok((found, dropped))
}

// ---- LZX, as Windows CE uses it for the pages of a packed section: one stream of its own per 4 KB page ----

struct Bits<'a> {
    p: &'a [u8],
    i: usize,
    b: u32,
    c: i32,
    over: u32,
}
impl Bits<'_> {
    fn need(&mut self, k: i32) {
        while self.c < k {
            let w = if self.i + 1 < self.p.len() {
                self.p[self.i] as u32 | (self.p[self.i + 1] as u32) << 8
            } else if self.i < self.p.len() {
                self.p[self.i] as u32
            } else {
                self.over += 1;
                0
            };
            self.i += 2;
            self.b |= w << (16 - self.c);
            self.c += 16;
        }
    }
    fn get(&mut self, k: i32) -> u32 {
        if k == 0 {
            return 0;
        }
        if k > 16 {
            let h = self.get(k - 16);
            return h << 16 | self.get(16);
        }
        self.need(k);
        let v = self.b >> (32 - k);
        self.b <<= k;
        self.c -= k;
        v
    }
}
struct Huff {
    cnt: [u16; 17],
    sym: Vec<u16>,
}
impl Huff {
    fn make(l: &[u8]) -> Option<Huff> {
        let mut h = Huff { cnt: [0; 17], sym: vec![0; l.len()] };
        for &x in l {
            h.cnt[x as usize] += 1;
        }
        let any = h.cnt[0] as usize != l.len();
        h.cnt[0] = 0;
        let mut left = 1i32;
        for i in 1..17 {
            left = left * 2 - h.cnt[i] as i32;
            if left < 0 {
                return None;
            }
        }
        if any && left != 0 {
            return None;
        }
        let mut o = [0u16; 18];
        for i in 1..17 {
            o[i + 1] = o[i] + h.cnt[i];
        }
        for (i, &x) in l.iter().enumerate() {
            if x != 0 {
                h.sym[o[x as usize] as usize] = i as u16;
                o[x as usize] += 1;
            }
        }
        Some(h)
    }
    fn dec(&self, r: &mut Bits) -> Option<usize> {
        let (mut code, mut first, mut idx) = (0i32, 0i32, 0i32);
        for l in 1..17 {
            code |= r.get(1) as i32;
            let c = self.cnt[l] as i32;
            if code - c < first {
                return self.sym.get((idx + code - first) as usize).map(|&s| s as usize);
            }
            idx += c;
            first = (first + c) << 1;
            code <<= 1;
        }
        None
    }
}
fn lens(r: &mut Bits, l: &mut [u8], mut a: usize, z: usize) -> Option<()> {
    let mut p = [0u8; 20];
    for x in p.iter_mut() {
        *x = r.get(4) as u8;
    }
    let h = Huff::make(&p)?;
    while a < z {
        let s = h.dec(r)?;
        if s == 17 || s == 18 {
            let mut n = if s == 17 { r.get(4) + 4 } else { r.get(5) + 20 };
            while n > 0 && a < z {
                l[a] = 0;
                a += 1;
                n -= 1;
            }
        } else if s == 19 {
            let mut n = r.get(1) + 4;
            let s = h.dec(r)?;
            if s > 16 {
                return None;
            }
            let v = ((l[a] as usize + 17 - s) % 17) as u8;
            while n > 0 && a < z {
                l[a] = v;
                a += 1;
                n -= 1;
            }
        } else {
            l[a] = ((l[a] as usize + 17 - s) % 17) as u8;
            a += 1;
        }
    }
    Some(())
}
fn lzx(input: &[u8], want: usize, slots: usize) -> Option<Vec<u8>> {
    let mut r = Bits { p: input, i: 0, b: 0, c: 0, over: 0 };
    let (mut ml, mut ll) = (vec![0u8; 256 + 400], vec![0u8; 249]);
    let (mut r0, mut r1, mut r2) = (1u32, 1u32, 1u32);
    let mut out: Vec<u8> = Vec::with_capacity(want);
    let (mut xb, mut pb) = ([0i32; 60], [0u32; 60]);
    let mut b = 0u32;
    for i in 0..60 {
        xb[i] = if i < 4 { 0 } else { ((i / 2 - 1) as i32).min(17) };
        pb[i] = b;
        b = b.wrapping_add(1 << xb[i]);
    }
    let tr = if r.get(1) != 0 { r.get(32) } else { 0 };
    while out.len() < want {
        let t = r.get(3);
        let len = r.get(24) as usize;
        if len == 0 || len > want - out.len() {
            return None;
        }
        if t == 3 {
            // The rest of this 16-bit word is padding, and a whole word of it if the header ended on a word's
            // end (as libmspack and wimlib read it: 1 to 16 bits, not 0 to 15). After the 24 bits of the length
            // fewer than 16 are held, so no whole word has to be given back.
            if r.c == 0 {
                r.need(16);
            }
            r.b = 0;
            r.c = 0;
            let w = |at: usize| input.get(at..at.checked_add(4)?).map(|x| u32::from_le_bytes(x.try_into().unwrap()));
            (r0, r1, r2) = (w(r.i)?, w(r.i + 4)?, w(r.i + 8)?);
            r.i += 12;
            out.extend_from_slice(input.get(r.i..r.i.checked_add(len)?)?);
            r.i += len + (len & 1);
            continue;
        }
        if t != 1 && t != 2 {
            return None;
        }
        let aligned = if t == 2 {
            let mut a = [0u8; 8];
            for x in a.iter_mut() {
                *x = r.get(3) as u8;
            }
            Some(Huff::make(&a)?)
        } else {
            None
        };
        lens(&mut r, &mut ml, 0, 256)?;
        lens(&mut r, &mut ml, 256, 256 + slots * 8)?;
        let m = Huff::make(&ml[..256 + slots * 8])?;
        lens(&mut r, &mut ll, 0, 249)?;
        let l = Huff::make(&ll)?;
        let end = out.len() + len;
        while out.len() < end {
            let s = m.dec(&mut r)?;
            if s < 256 {
                out.push(s as u8);
                continue;
            }
            let s = s - 256;
            let (mut mlen, sl) = (s & 7, s >> 3);
            if mlen == 7 {
                mlen += l.dec(&mut r)?;
            }
            mlen += 2;
            let d;
            if sl == 0 {
                d = r0;
            } else if sl == 1 {
                d = r1;
                r1 = r0;
                r0 = d;
            } else if sl == 2 {
                d = r2;
                r2 = r0;
                r0 = d;
            } else {
                let e = xb[sl];
                d = match &aligned {
                    Some(a) if e >= 3 => {
                        let v = r.get(e - 3) << 3;
                        pb[sl].wrapping_add(v).wrapping_add(a.dec(&mut r)? as u32).wrapping_sub(2)
                    }
                    _ => pb[sl].wrapping_add(r.get(e)).wrapping_sub(2),
                };
                r2 = r1;
                r1 = r0;
                r0 = d;
            }
            let d = d as usize;
            if d == 0 || d > out.len() || out.len() + mlen > end {
                return None;
            }
            for _ in 0..mlen {
                out.push(out[out.len() - d]);
            }
        }
    }
    if tr != 0 && out.len() > 10 {
        // calls of x86 code, which the packer rewrote; never met on this ARM unit, kept so that the result is LZX's
        let mut i = 0;
        while i < out.len() - 10 {
            if out[i] != 0xe8 {
                i += 1;
                continue;
            }
            let a = i32::from_le_bytes(out[i + 1..i + 5].try_into().unwrap());
            if a >= -(i as i32) && a < tr as i32 {
                let v = if a >= 0 { a - i as i32 } else { a + tr as i32 };
                out[i + 1..i + 5].copy_from_slice(&v.to_le_bytes());
            }
            i += 5;
        }
    }
    (r.over <= 2).then_some(out)
}

/// A packed section or file: u24 size, u24 end of each 4 KB page, then the pages (as they are, empty for zeros,
/// or 16 bytes and an LZX stream with a 64 KB window).
fn expand(b: &[u8]) -> Res<Vec<u8>> {
    let u3 = |o: usize| b.get(o..o + 3).map(|x| x[0] as usize | (x[1] as usize) << 8 | (x[2] as usize) << 16).ok_or("a packed section is cut short");
    let size = u3(0)?;
    let n = size.div_ceil(4096);
    let mut pos = 3 + 3 * n;
    let mut out = Vec::with_capacity(size);
    for i in 0..n {
        let end = u3(3 + 3 * i)?;
        let want = 4096.min(size - out.len());
        let c = b.get(pos..end).ok_or("a packed section's page table is wrong")?;
        pos = end;
        if c.is_empty() {
            out.resize(out.len() + want, 0);
        } else if c.len() == want {
            out.extend_from_slice(c);
        } else {
            // 16 bytes before the stream: a word, the page's size, the stream's size, the page's size again
            if c.len() < 16 || le32(c, 4)? as usize != want || le32(c, 12)? as usize != want || le32(c, 8)? as usize != c.len() - 16 {
                return err("a packed page's header does not fit the page");
            }
            out.extend(lzx(&c[16..], want, 32).ok_or("a packed page does not unpack")?);
        }
    }
    if pos != b.len() {
        return err("a packed section's page table does not end where the section does");
    }
    Ok(out)
}

pub struct Section {
    pub vsize: u32,
    pub rva: u32,
    pub psize: u32,
    pub ptr: u32,
    pub flags: u32,
}
pub struct Module {
    pub name: String,
    pub base: u32,
    pub size: u32,
    pub built: u32,
    pub sections: Vec<Section>,
    /// export, import, resource, exception, security, fixup, debug, ...: (address in the module, size)
    pub dirs: Vec<(u32, u32)>,
}
pub struct Image {
    pub d: Vec<u8>,
    pub modules: Vec<Module>,
    pub files: usize,
    packed_blocks: u64,
}

/// What an ARM instruction may change of the registers (a bit each), and whether what follows it is reached
/// from elsewhere only. On the safe side: an instruction not known here counts as changing what it names.
fn arm_effect(w: u32) -> (u32, bool) {
    const CALL: u32 = 0x500f; // r0-r3, r12 and lr: what a called function may change
    let (rn, rd) = (1u32 << (w >> 16 & 15), 1u32 << (w >> 12 & 15));
    if w >> 28 == 0xf {
        return (if w & 0x0e00_0000 == 0x0a00_0000 { CALL } else { 0 }, false); // blx to an address
    }
    let (mask, jumps) = match w >> 25 & 7 {
        0 if w & 0x0fff_ffd0 == 0x012f_ff10 => {
            if w & 0x20 != 0 { (CALL, false) } else { (0, true) } // blx, bx through a register
        }
        0 if w & 0x90 == 0x90 => (rd | rn, false), // multiplies, swaps, loads and stores of halves
        0 | 1 => {
            // the four comparisons change the flags only
            if (8..12).contains(&(w >> 21 & 15)) && w & 0x0010_0000 != 0 { (0, false) } else { (rd, false) }
        }
        2 | 3 => {
            let load = if w & 0x0010_0000 != 0 { rd } else { 0 };
            let writes_back = w & 0x0100_0000 == 0 || w & 0x0020_0000 != 0;
            (load | if writes_back { rn } else { 0 }, false)
        }
        4 => ((if w & 0x0010_0000 != 0 { w & 0xffff } else { 0 }) | if w & 0x0020_0000 != 0 { rn } else { 0 }, false),
        5 => {
            if w & 0x0100_0000 != 0 { (CALL, false) } else { (0, true) } // bl, b
        }
        _ => {
            if w & 0x0f00_0000 == 0x0f00_0000 { (CALL, false) } else { (rd, false) } // a system call; a coprocessor
        }
    };
    (mask, (jumps || mask & 0x8000 != 0) && w >> 28 == 0xe)
}

/// a name that can stand in a line of the table: printable ASCII without spaces, of a length its reader takes
fn plain_name(name: &str) -> bool {
    (1..=100).contains(&name.len()) && name.bytes().all(|b| b.is_ascii_graphic())
}

impl Image {
    pub fn parse(d: Vec<u8>) -> Res<Image> {
        if d.len() < 0x48 || &d[0x40..0x44] != b"ECEC" {
            return err("not a Windows CE ROM image (no ECEC mark)");
        }
        let off = |a: u32| -> Res<usize> { a.checked_sub(BASE).map(|x| x as usize).filter(|&x| x < d.len()).ok_or_else(|| format!("address {a:#x} is outside the image")) };
        let hdr = off(le32(&d, 0x44)?)?;
        if le32(&d, hdr + 8)? != BASE || le32(&d, hdr + 12)?.wrapping_sub(BASE) as usize != d.len() {
            return err(format!(
                "the ROM header does not match the image's size ({} bytes unpacked, the header says {}): the dump is damaged there, or this is another kind of image",
                d.len(),
                le32(&d, hdr + 12)?.wrapping_sub(BASE)
            ));
        }
        let (count, files) = (le32(&d, hdr + 16)? as usize, le32(&d, hdr + 48)? as usize);
        if count > 4096 {
            return err("the ROM header names too many modules");
        }
        let mut modules = vec![];
        let mut in_all = 0;
        for i in 0..count {
            let p = hdr + 84 + 32 * i;
            let (name, e, o) = (off(le32(&d, p + 16)?)?, off(le32(&d, p + 20)?)?, off(le32(&d, p + 24)?)?);
            let n = le16(&d, e)? as usize;
            in_all += n;
            if n > MOST_SECTIONS || in_all > MOST_SECTIONS_IN_ALL {
                return err(format!("module {} of the image names too many sections", cstr(&d, name)));
            }
            let mut sections = vec![];
            for k in 0..n {
                let s = o + 24 * k;
                sections.push(Section { vsize: le32(&d, s)?, rva: le32(&d, s + 4)?, psize: le32(&d, s + 8)?, ptr: le32(&d, s + 12)?, flags: le32(&d, s + 20)? });
            }
            let dirs = (0..9).map(|k| Ok((le32(&d, e + 0x24 + 8 * k)?, le32(&d, e + 0x24 + 8 * k + 4)?))).collect::<Res<Vec<_>>>()?;
            modules.push(Module { name: cstr(&d, name), base: le32(&d, e + 8)?, size: le32(&d, e + 20)?, built: le32(&d, e + 32)?, sections, dirs });
        }
        Ok(Image { d, modules, files, packed_blocks: 0 })
    }
    pub fn sha256(&self) -> String {
        hex(&Sha256::digest(&self.d))
    }
    /// When the system was built, seconds since 1970: the time in GraphicsLib.dll, a library of the unit's maker
    /// that is rebuilt with each release (Microsoft's and other suppliers' modules carry other times, some none).
    /// Without that library the newest time that is not in the future.
    pub fn built(&self) -> u32 {
        if let Ok(m) = self.module("GraphicsLib.dll") {
            return m.built;
        }
        // some modules carry no real time (0, all ones, a year yet to come)
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|t| t.as_secs()).unwrap_or(u64::MAX);
        self.modules.iter().map(|m| m.built).filter(|&t| t > 946_684_800 && (t as u64) <= now).max().unwrap_or(0)
    }
    pub fn module(&self, name: &str) -> Res<&Module> {
        self.modules.iter().find(|m| m.name.eq_ignore_ascii_case(name)).ok_or_else(|| format!("the image has no {name}"))
    }
    /// an address of a module in memory; the sums are checked, because both numbers are the file's
    fn va(&self, m: &Module, rva: u32) -> Res<u32> {
        m.base.checked_add(rva).ok_or_else(|| format!("{}: {rva:#x} is no address in it", m.name))
    }
    fn section<'a>(&self, m: &'a Module, rva: u32) -> Res<&'a Section> {
        m.sections.iter().find(|s| s.rva <= rva && (rva as u64) < s.rva as u64 + s.vsize.max(s.psize) as u64).ok_or_else(|| format!("{}: {rva:#x} is in no section", m.name))
    }
    /// Where an address of a module lies in the image file, and the bytes from there to the end of what the file
    /// has of its section. Only for sections that are not packed. An address behind the section's bytes (it is
    /// zeros in memory) is refused: nothing read here lies there in an image that is whole.
    fn span(&self, m: &Module, rva: u32) -> Res<(usize, &[u8])> {
        let s = self.section(m, rva)?;
        if s.flags & 0x2000 != 0 {
            return err(format!("{}: the section at {:#x} is packed", m.name, s.rva));
        }
        let outside = || format!("{}: {rva:#x} lies outside the image", m.name);
        let start = s.ptr.checked_sub(BASE).ok_or_else(outside)? as usize;
        let end = start.saturating_add(s.psize as usize).min(self.d.len());
        let at = start + (rva - s.rva) as usize;
        if at >= end {
            return err(outside());
        }
        Ok((at, &self.d[at..end]))
    }
    /// where an address of a module lies in the image file: a word of an unpacked section
    pub fn place(&self, m: &Module, rva: u32) -> Res<usize> {
        let (at, bytes) = self.span(m, rva)?;
        if bytes.len() < 4 {
            return err(format!("{}: {rva:#x} lies outside the image", m.name));
        }
        Ok(at)
    }
    /// the bytes of the section that holds an address, unpacked if need be, and the address's place in them
    fn bytes(&self, m: &Module, rva: u32) -> Res<(Vec<u8>, usize)> {
        let s = self.section(m, rva)?;
        let outside = || format!("{}: a section lies outside the image", m.name);
        let at = s.ptr.checked_sub(BASE).ok_or_else(outside)? as usize;
        let raw = at.checked_add(s.psize as usize).and_then(|end| self.d.get(at..end)).ok_or_else(outside)?;
        let data = if s.flags & 0x2000 != 0 { expand(raw)? } else { raw.to_vec() };
        Ok((data, (rva - s.rva) as usize))
    }
    /// name -> address in the module
    pub fn exports(&self, m: &Module) -> Res<BTreeMap<String, u32>> {
        self.exports_noted(m, &mut vec![])
    }
    /// The same, saying what was left out: an export whose name cannot stand in a line of the table, whose number
    /// is not in the table of addresses, or that is passed on to another library (its address is a text then).
    fn exports_noted(&self, m: &Module, notes: &mut Vec<String>) -> Res<BTreeMap<String, u32>> {
        let bad = || format!("{}: its export table is not one", m.name);
        let (dir, dir_size) = m.dirs[0];
        let ed = self.span(m, dir)?.1;
        let word = |at: usize| le32(ed, at).map_err(|_| bad());
        let (functions, count) = (word(20)? as usize, word(24)? as usize);
        if count > 20000 || functions > 65536 {
            return err(bad());
        }
        let (funcs, names, ords) = (self.span(m, word(28)?)?.1, self.span(m, word(32)?)?.1, self.span(m, word(36)?)?.1);
        let mut out = BTreeMap::new();
        for i in 0..count {
            let name = self.span(m, le32(names, 4 * i).map_err(|_| bad())?).map(|s| cstr(s.1, 0)).unwrap_or_default();
            if !plain_name(&name) {
                let shown: String = name.chars().take(40).map(|c| if c.is_ascii_graphic() { c } else { '?' }).collect();
                notes.push(format!("{}: export {i} has no plain name (\"{shown}\"): left out", m.name));
                continue;
            }
            let number = le16(ords, 2 * i).map_err(|_| bad())? as usize;
            if number >= functions {
                notes.push(format!("{}: {name} has a number that its table of addresses lacks: left out", m.name));
                continue;
            }
            let rva = le32(funcs, 4 * number).map_err(|_| bad())?;
            if rva >= dir && rva - dir < dir_size {
                notes.push(format!("{}: {name} is passed on to another library: left out", m.name));
                continue;
            }
            out.insert(name, rva);
        }
        Ok(out)
    }
    /// The exception table: a function's address in memory -> its length in bytes. The length is counted in
    /// instructions: of four bytes, or of two where the entry's flag says Thumb code.
    pub fn functions(&self, m: &Module) -> Res<BTreeMap<u32, u32>> {
        let (rva, size) = m.dirs[3];
        if rva == 0 {
            return Ok(BTreeMap::new());
        }
        let (data, at) = self.bytes(m, rva)?;
        let mut out = BTreeMap::new();
        for i in 0..size as usize / 8 {
            let w = le32(&data, at + 8 * i + 4)?;
            out.insert(le32(&data, at + 8 * i)?, (w >> 8 & 0x3fffff) * if w & 0x4000_0000 != 0 { 4 } else { 2 });
        }
        Ok(out)
    }

    /// The word that LVS.dll's threads wait for (the display's serial link: touch). LVS_PowerUp sets it to 1 after
    /// a snapshot start; the machine has no such start and sets it itself. Found as that function's store of 1
    /// to a word of the library's own data: `ldr rB, [pc, #x]` .. `mov rA, #1` .. `str rA, [rB]`. An error: this
    /// image's LVS.dll has no such store (the small recovery image), or the code is shaped differently.
    /// The machine writes to that address, so a guess will not do: each register is followed through the
    /// function (what it was loaded with is forgotten when anything else may have changed it, and wherever the
    /// code is reached by a jump), and exactly one word of the library's writable data must come out.
    fn wake(&self) -> Res<u32> {
        let m = self.module("LVS.dll")?;
        let rva = *self.exports(m)?.get("LVS_PowerUp").ok_or("LVS.dll has no LVS_PowerUp")?;
        if rva & 3 != 0 {
            return err("LVS_PowerUp is Thumb code, which is not read here");
        }
        let len = self.functions(m)?.get(&self.va(m, rva)?).copied().ok_or("LVS_PowerUp is not in LVS.dll's exception table, so its length is not known")?.min(0x400);
        let code = self.span(m, rva)?.1;
        let n = (len as usize / 4).min(code.len() / 4);
        let word = |i: usize| u32::from_le_bytes(code[4 * i..4 * i + 4].try_into().unwrap());
        // where a jump inside the function lands, nothing is known of the registers
        let mut lands = vec![false; n];
        for i in 0..n {
            let w = word(i);
            if w >> 28 != 0xf && w & 0x0e00_0000 == 0x0a00_0000 {
                let to = i as i64 + 2 + (((w & 0x00ff_ffff) << 8) as i32 >> 8) as i64;
                if (0..n as i64).contains(&to) {
                    lands[to as usize] = true;
                }
            }
        }
        let mut literal = [None::<u32>; 16]; // what each register holds from the literal pool
        let mut one = [false; 16]; // which registers hold 1
        let mut hits: Vec<u32> = vec![];
        #[allow(clippy::needless_range_loop)] // i is the instruction's number, used for more than lands
        for i in 0..n {
            if lands[i] {
                (literal, one) = ([None; 16], [false; 16]);
            }
            let w = word(i);
            let (rn, rd) = ((w >> 16 & 15) as usize, (w >> 12 & 15) as usize);
            if w & 0xff7f_0000 == 0xe51f_0000 && rd != 15 {
                // ldr rd, [pc, #+-imm]
                let imm = (w & 0xfff) as i64;
                let at = 4 * i as i64 + 8 + if w & 0x0080_0000 != 0 { imm } else { -imm };
                literal[rd] = usize::try_from(at).ok().and_then(|at| le32(code, at).ok());
                one[rd] = false;
            } else if w & 0xffff_0fff == 0xe3a0_0001 && rd != 15 {
                one[rd] = true; // mov rd, #1
                literal[rd] = None;
            } else if w & 0xfff0_0fff == 0xe580_0000 {
                // str rd, [rn]
                if let (true, Some(a)) = (one[rd], literal[rn]) {
                    if !hits.contains(&a) {
                        hits.push(a);
                    }
                }
            } else {
                let (changed, leaves) = arm_effect(w);
                for r in 0..16 {
                    if leaves || changed >> r & 1 != 0 {
                        (literal[r], one[r]) = (None, false);
                    }
                }
            }
        }
        // a word of the library's own data that can be written: its code and its constants are not
        let own = |a: u32| a.checked_sub(m.base).is_some_and(|r| m.sections.iter().any(|s| s.flags & 0x8000_0000 != 0 && s.flags & 0x20 == 0 && s.rva <= r && (r - s.rva) as u64 + 4 <= s.vsize as u64));
        hits.retain(|&a| own(a));
        match hits.as_slice() {
            [a] => Ok(*a),
            [] => err("LVS_PowerUp stores no 1 to a word of LVS.dll's data in the way the known images do"),
            many => err(format!("LVS_PowerUp stores 1 to {} words of LVS.dll's data, and which of them is the wake flag is not known", many.len())),
        }
    }

    /// What the machine has to know about this image, as text: one line a fact. The graphics stand-in replaces the
    /// first instruction of every export of libegl.dll and libGLESv2.dll (`fn`: name, address, place in the image
    /// file, the four bytes there now), keeps texts and a stub in the bodies of two functions that then never run
    /// (`*_pad`: address, place, length), and calls five functions of coredll.dll. `lvs_awake`: see wake.
    /// Made from the unit's files, so it is private like them, and fits only the image with that hash.
    #[allow(dead_code)]
    pub fn table(&self) -> Res<String> {
        Ok(self.table_noted()?.0)
    }
    /// The table, and what the user should know of how it came out: no wake flag (no touch), exports left out.
    /// A pad's length is the function's own, whatever it is: whether the stand-in's texts fit is for the machine
    /// to say, which knows them.
    pub fn table_noted(&self) -> Res<(String, Vec<String>)> {
        let mut notes = vec![];
        let mut t = format!("# made by ihu from the OS image below; fits no other\nimage_sha256 {}\nimage_size {}\n", self.sha256(), self.d.len());
        let core = self.module("coredll.dll")?;
        let ex = self.exports(core)?;
        for f in ["Sleep", "malloc", "free", "CreateFileW", "DeviceIoControl"] {
            let rva = ex.get(f).ok_or(format!("coredll.dll has no {f}"))?;
            t += &format!("{} {:#x}\n", f.to_lowercase(), self.va(core, *rva)?);
        }
        for (module, wanted, tag) in [("libIMGegl.dll", Some("IMGeglQueryString"), "egl"), ("libGLESv2.dll", None, "gles")] {
            let m = self.module(module)?;
            let (ex, lens) = (self.exports(m)?, self.functions(m)?);
            let len = |k: &str| ex.get(k).and_then(|rva| m.base.checked_add(*rva)).and_then(|a| lens.get(&a)).copied().unwrap_or(0);
            let name = match wanted {
                Some(n) => n.to_string(),
                // the longest exported one (the first of the longest, by name from the end)
                None => ex.keys().rev().max_by_key(|k| len(k)).cloned().ok_or("no exports")?,
            };
            let rva = *ex.get(&name).ok_or(format!("{module} has no {name}"))?;
            if rva & 3 != 0 {
                return err(format!("{module}: {name} is Thumb code, which cannot keep the stand-in's texts"));
            }
            let (at, room) = self.span(m, rva)?;
            let n = len(&name);
            if n <= 8 {
                return err(format!("{module}: its exception table gives {name} no length, so there is no room known for the stand-in's texts"));
            }
            if n as usize > room.len() {
                return err(format!("{module}: {name} is {n} bytes long by the exception table, more than is left of its section"));
            }
            t += &format!("# {tag}_pad: the body of {name}\n{tag}_pad {:#x} {:#x} {}\n", self.va(m, rva)? + 4, at + 4, n - 4);
        }
        match self.wake() {
            Ok(a) => t += &format!("lvs_awake {a:#x}\n"),
            Err(e) => notes.push(format!("no wake flag of the display's link, so the screen will show and touches may not arrive: {e}")),
        }
        for module in ["libEGL.dll", "libGLESv2.dll"] {
            let m = self.module(module)?;
            for (name, rva) in self.exports_noted(m, &mut notes)? {
                if rva & 1 != 0 {
                    return err(format!("{module}: {name} is Thumb code, which the stand-in cannot replace"));
                }
                let o = self.place(m, rva)?;
                t += &format!("fn {name} {:#x} {o:#x} {:#010x}\n", self.va(m, rva)?, le32(&self.d, o)?);
            }
        }
        Ok((t, notes))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lz4_blocks() {
        // 5 literals "abcde", then a copy of 9 from 5 back, then the last literal "!"
        let src = [0x55, b'a', b'b', b'c', b'd', b'e', 5, 0, 0x10, b'!'];
        assert_eq!(lz4(&src, 15).unwrap(), b"abcdeabcdeabcd!");
        assert!(lz4(&src, 14).is_none() && lz4(&src[..7], 15).is_none());
        assert!(lz4(&[0x05, b'a', 9, 0], 10).is_none()); // a copy from before the start
    }

    #[test]
    fn a_broken_image_is_refused_not_trusted() {
        assert!(Image::parse(vec![0; 100]).is_err());
        let mut d = vec![0u8; 0x100];
        d[0x40..0x44].copy_from_slice(b"ECEC");
        d[0x44..0x48].copy_from_slice(&0x9000_0000u32.to_le_bytes());
        assert!(Image::parse(d.clone()).is_err()); // the header's address is outside
        d[0x44..0x48].copy_from_slice(&(BASE + 0x80).to_le_bytes());
        assert!(Image::parse(d).is_err()); // the header does not describe this file
    }

    fn put32(d: &mut [u8], at: usize, v: u32) {
        d[at..at + 4].copy_from_slice(&v.to_le_bytes());
    }

    /// an image without modules, `size` bytes long by its header
    fn empty_image(size: usize) -> Vec<u8> {
        let mut d = vec![0u8; size];
        d[0x40..0x44].copy_from_slice(b"ECEC");
        put32(&mut d, 0x44, BASE + 0x80);
        put32(&mut d, 0x88, BASE);
        put32(&mut d, 0x8c, BASE + size as u32);
        d
    }

    /// a block as the dump has them, the bytes kept as they are (LZ4 of literals only)
    fn block(data: &[u8]) -> Vec<u8> {
        let mut packed = vec![0xf0];
        let mut left = data.len() - 15;
        while left >= 255 {
            packed.push(255);
            left -= 255;
        }
        packed.push(left as u8);
        packed.extend_from_slice(data);
        let mut b = vec![0u8; 4];
        b.extend((data.len() as u32).to_le_bytes());
        b.extend((packed.len() as u32 + 12).to_le_bytes());
        b.extend(packed);
        b
    }

    fn dump(name: &str, blocks: &[Vec<u8>]) -> std::fs::File {
        use std::io::Write;
        let path = std::env::temp_dir().join(format!("ihu-test-{}-{name}", std::process::id()));
        let mut f = std::fs::OpenOptions::new().read(true).write(true).create(true).truncate(true).open(&path).unwrap();
        let _ = std::fs::remove_file(&path); // it lives as long as it is open
        for (i, b) in blocks.iter().enumerate() {
            f.seek(SeekFrom::Start(i as u64 * STRIDE)).unwrap();
            f.write_all(b).unwrap();
        }
        f.set_len((blocks.len() as u64 + 1) * STRIDE).unwrap();
        f
    }

    #[test]
    fn an_image_ends_where_its_header_says() {
        // what an older, longer image left behind at the next step is not part of this one
        let image = empty_image(0x300);
        let mut f = dump("end", &[block(&image), block(&[7u8; 0x200])]);
        let (found, dropped) = find(&mut f).unwrap();
        assert!(dropped.is_empty(), "{dropped:?}");
        assert_eq!(found.len(), 1);
        assert_eq!((found[0].offset, found[0].image.packed_blocks), (0, 1));
        assert_eq!(found[0].image.d, image);
    }

    #[test]
    fn an_image_that_is_dropped_is_named() {
        // its header promises more than its blocks give
        let mut image = empty_image(0x300);
        put32(&mut image, 0x8c, BASE + 0x5000);
        let mut f = dump("dropped", &[block(&image)]);
        let (found, dropped) = find(&mut f).unwrap();
        assert!(found.is_empty());
        assert!(dropped.len() == 1 && dropped[0].contains("0x0") && dropped[0].contains("header"), "{dropped:?}");
    }

    #[test]
    fn too_many_sections_are_refused() {
        let mut d = empty_image(0x400);
        put32(&mut d, 0x90, 1); // one module, its record at 0x80 + 84
        for (at, v) in [(16, 0x200), (20, 0x300), (24, 0x300)] {
            put32(&mut d, 0x80 + 84 + at, BASE + v);
        }
        d[0x300..0x302].copy_from_slice(&5000u16.to_le_bytes());
        assert!(Image::parse(d).err().unwrap().contains("too many sections"));
    }

    const LIB: u32 = 0x9000_0000;
    const FLAG: u32 = LIB + 0x3008;

    /// An image of one library, LVS.dll: code and tables in one section at 0x1000 (the export table first, the
    /// exception table at 0x1400, the first function's code at 0x1800), and 0x100 bytes of data at 0x3000 that
    /// the file does not hold. `exports`: name, address in the library, number.
    fn library(exports: &[(&str, u32, u16)], functions: u32, code: &[u32]) -> Image {
        let mut d = vec![0u8; 0x2000];
        let at = |rva: u32| rva as usize; // the section lies in the file where it lies in the library
        put32(&mut d, at(0x1000) + 20, functions);
        put32(&mut d, at(0x1000) + 24, exports.len() as u32);
        for (k, table) in [0x1040u32, 0x1080, 0x10c0].into_iter().enumerate() {
            put32(&mut d, at(0x1000) + 28 + 4 * k, table);
        }
        for (i, (name, rva, number)) in exports.iter().enumerate() {
            let text = 0x1100 + 0x80 * i as u32;
            d[at(text)..at(text) + name.len()].copy_from_slice(name.as_bytes());
            put32(&mut d, at(0x1080) + 4 * i, text);
            d[at(0x10c0) + 2 * i..at(0x10c0) + 2 * i + 2].copy_from_slice(&number.to_le_bytes());
            if (*number as u32) < 16 {
                put32(&mut d, at(0x1040) + 4 * *number as usize, *rva);
            }
        }
        put32(&mut d, at(0x1400), LIB + 0x1800);
        put32(&mut d, at(0x1404), (code.len() as u32) << 8 | 0x4000_0000);
        for (i, w) in code.iter().enumerate() {
            put32(&mut d, at(0x1800) + 4 * i, *w);
        }
        let sections = vec![
            Section { vsize: 0x1000, rva: 0x1000, psize: 0x1000, ptr: BASE + 0x1000, flags: 0x6000_0020 },
            Section { vsize: 0x100, rva: 0x3000, psize: 0, ptr: 0, flags: 0xc000_0040 },
        ];
        let mut dirs = vec![(0, 0); 9];
        (dirs[0], dirs[3]) = ((0x1000, 0x400), (0x1400, 8));
        Image { d, modules: vec![Module { name: "LVS.dll".into(), base: LIB, size: 0x4000, built: 0, sections, dirs }], files: 0, packed_blocks: 0 }
    }

    /// LVS_PowerUp with this code, and behind it the words its `ldr rX, [pc, ..]` load
    fn power_up(code: &[u32]) -> Image {
        library(&[("LVS_PowerUp", 0x1800, 0)], 1, code)
    }
    /// `ldr rd, [pc, ..]` at instruction `i` for the word at instruction `to`
    fn ldr(rd: u32, i: u32, to: u32) -> u32 {
        0xe59f_0000 | rd << 12 | (4 * to - 4 * i - 8)
    }
    const MOV_R3_1: u32 = 0xe3a0_3001;
    const STR_R3_R2: u32 = 0xe582_3000;
    const RETURN: u32 = 0xe12f_ff1e; // bx lr

    #[test]
    fn the_wake_flag_is_found() {
        let image = power_up(&[0xe92d_4010, ldr(2, 1, 5), MOV_R3_1, STR_R3_R2, RETURN, FLAG]);
        assert_eq!(image.wake(), Ok(FLAG));
        assert!(image.table_noted().is_err()); // an image of this library alone has no table
    }

    #[test]
    fn the_wake_flag_is_not_guessed() {
        let none = |code: &[u32]| {
            let got = power_up(code).wake();
            assert!(got.is_err(), "{got:x?}");
        };
        // the register is no longer 1 at the store: mov r3, #0
        none(&[ldr(2, 0, 5), MOV_R3_1, 0xe3a0_3000, STR_R3_R2, RETURN, FLAG]);
        // the address was replaced by what lies there: ldr r2, [r2]
        none(&[ldr(2, 0, 5), 0xe592_2000, MOV_R3_1, STR_R3_R2, RETURN, FLAG]);
        // a call through a register in between: blx r4
        none(&[ldr(2, 0, 5), MOV_R3_1, 0xe12f_ff34, STR_R3_R2, RETURN, FLAG]);
        // the store is reached by a jump from elsewhere: beq to it
        none(&[0x0a00_0001, ldr(2, 1, 5), MOV_R3_1, STR_R3_R2, RETURN, FLAG]);
        // the 1 is given on a condition only: movne r3, #1
        none(&[ldr(2, 0, 5), 0x13a0_3001, STR_R3_R2, RETURN, 0, FLAG]);
        // popped from the stack after the load: pop {r2}
        none(&[ldr(2, 0, 5), MOV_R3_1, 0xe8bd_0004, STR_R3_R2, RETURN, FLAG]);
        // two words are set: which one is it?
        none(&[ldr(2, 0, 7), MOV_R3_1, STR_R3_R2, ldr(2, 3, 8), MOV_R3_1, STR_R3_R2, RETURN, FLAG, FLAG + 4]);
        // not the library's data: its code, another library's address
        none(&[ldr(2, 0, 4), MOV_R3_1, STR_R3_R2, RETURN, LIB + 0x1800]);
        none(&[ldr(2, 0, 4), MOV_R3_1, STR_R3_R2, RETURN, 0xa000_3008]);
        // the last word of the data that is no whole word any more
        none(&[ldr(2, 0, 4), MOV_R3_1, STR_R3_R2, RETURN, LIB + 0x30fe]);
    }

    #[test]
    fn only_exports_with_plain_names_and_code_of_their_own_are_taken() {
        let long = "x".repeat(101);
        let image = library(
            &[
                ("good", 0x1800, 0),
                ("two words", 0x1800, 1),
                ("new\nfn evil 1 2 3", 0x1800, 2),
                (&long, 0x1800, 3),
                ("", 0x1800, 4),
                ("caf\u{e9}", 0x1800, 5),
                ("no_such_number", 0x1800, 40),
                ("passed_on", 0x1100, 6), // its address is a text inside the export table
                ("fine_too", 0x1804, 7),
            ],
            8,
            &[RETURN, RETURN],
        );
        let mut notes = vec![];
        let ex = image.exports_noted(&image.modules[0], &mut notes).unwrap();
        assert_eq!(ex.keys().map(String::as_str).collect::<Vec<_>>(), ["fine_too", "good"]);
        assert_eq!(notes.len(), 7, "{notes:?}");
        assert!(notes.iter().all(|n| !n.contains('\n')));
    }

    #[test]
    fn offsets_from_the_file_are_checked() {
        let mut image = power_up(&[RETURN]);
        let lvs = |image: &Image| image.modules[0].sections.len();
        assert_eq!(lvs(&image), 2);
        let m = &image.modules[0];
        assert_eq!(image.place(m, 0x1800), Ok(0x1800));
        assert_eq!(image.place(m, 0x1ffc), Ok(0x1ffc));
        assert!(image.place(m, 0x1ffe).is_err()); // no whole word left
        assert!(image.place(m, 0x3000).is_err()); // data that the file does not hold
        assert!(image.place(m, 0xffff_fff0).is_err());
        // a section that claims to lie before the image, one whose end wraps round, one that runs out of the file
        image.modules[0].sections[0].ptr = 0x1000;
        assert!(image.place(&image.modules[0], 0x1800).is_err() && image.exports(&image.modules[0]).is_err());
        image.modules[0].sections[0] = Section { vsize: 0xffff_ffff, rva: 0x1000, psize: 0xffff_ffff, ptr: BASE + 0x1000, flags: 0x20 };
        assert_eq!(image.place(&image.modules[0], 0x1800), Ok(0x1800));
        assert!(image.place(&image.modules[0], 0x8000).is_err());
        assert!(image.functions(&image.modules[0]).is_err());
        image.modules[0].base = 0xffff_f000;
        assert!(image.wake().is_err());
    }

    #[test]
    fn an_uncompressed_lzx_block_is_read() {
        // no translation (1 bit), type 3 (3 bits), length 5 (24 bits): 28 bits, so 4 bits of padding. (A page's
        // first block never ends on a word's end; the whole word of padding comes only after a packed block.)
        let mut s = vec![];
        #[allow(clippy::identity_op)] // the zero is a field of the word, written out
        let bits: u32 = 0 << 31 | 3 << 28 | 5 << 4;
        s.extend(((bits >> 16) as u16).to_le_bytes());
        s.extend((bits as u16).to_le_bytes());
        s.extend([1, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0]);
        s.extend(b"hello\0");
        assert_eq!(lzx(&s, 5, 32).unwrap(), b"hello");
    }

    /// An imported unit, named in IHU_TEST_UNIT: the image found in the dump and the table made of it are what
    /// the import wrote. Reads the dump (minutes), writes nothing.
    /// cargo test --release --manifest-path tool/Cargo.toml -- --ignored an_imported_unit
    #[test]
    #[ignore]
    fn an_imported_unit_comes_out_as_before() {
        let name = std::env::var("IHU_TEST_UNIT").expect("IHU_TEST_UNIT: the name of a unit in units/");
        let unit = crate::unit::open(&name).unwrap();
        let image = Image::parse(std::fs::read(unit.image()).unwrap()).unwrap();
        let (table, notes) = image.table_noted().unwrap();
        assert!(notes.is_empty(), "{notes:?}");
        assert!(table == std::fs::read_to_string(unit.table()).unwrap(), "the table made now differs from the unit's image.tab");
        let (found, dropped) = find(&mut std::fs::File::open(unit.emmc()).unwrap()).unwrap();
        assert!(dropped.is_empty(), "{dropped:?}");
        let same: Vec<&Found> = found.iter().filter(|x| x.offset == unit.info.image_offset).collect();
        assert_eq!(same.len(), 1);
        assert!(same[0].image.d == image.d, "the image unpacked now differs from the unit's image.nb0");
        assert_eq!(same[0].image.sha256(), unit.info.image_sha256);
    }
}
