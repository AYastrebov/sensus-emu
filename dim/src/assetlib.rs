//! A CGI Studio asset library (starts cd 51 00 00), as the driver display's asset partitions hold it once unpacked.
//! Layout: read from the bytes of a display's library.
use std::collections::HashMap;

pub const BITMAP: u32 = 0x0007;
pub const SCENE: u32 = 0x0981;
pub const COMPOSITE: u32 = 0x0982;
pub const TARGET: u32 = 0x2203;

pub struct Lib {
    pub d: Vec<u8>,
    base: usize,
    names: usize,
    /// (type, full name) -> (offset in the file, size)
    pub items: HashMap<(u32, String), (usize, usize)>,
}

pub type Res<T> = Result<T, String>;

impl Lib {
    pub fn open(path: &std::path::Path) -> Res<Lib> {
        let d = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let head = &d[..d.len().min(0x40)];
        let base = head
            .windows(4)
            .position(|w| w == [0xcd, 0x51, 0, 0])
            .ok_or(format!("{}: not an asset library", path.display()))?;
        let mut l = Lib {
            d,
            base,
            names: 0,
            items: HashMap::new(),
        };
        l.names = l.u32(base + 0x58)? as usize;
        let ntypes = l.u32(base + 0x7c)? as usize;
        if ntypes > 200 {
            return Err("the library names too many types".into());
        }
        let data0 = l.u32(base + 0x80 + 8)? as usize;
        for i in 0..ntypes {
            let row = base + 0x80 + 16 * i;
            let (ty, dir) = (l.u32(row)?, base + l.u32(row + 4)? as usize);
            let count = l.u32(dir + 4)? as usize;
            if count > 100_000 {
                return Err("a directory of the library is too long".into());
            }
            for k in 0..count {
                let e = dir + 12 + 20 * k;
                let (name, off) = (l.u32(e)?, l.u32(e + 12)? as usize);
                let o = base + data0 + off;
                let (size, ity, inm) = (l.u32(o)? as usize, l.u32(o + 4)?, l.u32(o + 8)?);
                if ity != ty || inm != name || o + size > l.d.len() {
                    return Err(format!(
                        "the library's directory and its item at {o:#x} disagree"
                    ));
                }
                l.items.insert((ty, l.name(name)), (o, size));
            }
        }
        Ok(l)
    }
    pub fn u32(&self, o: usize) -> Res<u32> {
        self.d
            .get(o..o + 4)
            .map(|b| u32::from_le_bytes(b.try_into().unwrap()))
            .ok_or(format!("the library ends before {o:#x}"))
    }
    /// a name of the name table, by its offset there
    pub fn name(&self, off: u32) -> String {
        let o = self.base + self.names + off as usize;
        let Some(n) = self
            .d
            .get(o..o + 2)
            .map(|b| u16::from_le_bytes([b[0], b[1]]) as usize)
        else {
            return String::new();
        };
        self.d
            .get(o + 2..o + 1 + n)
            .map(|b| String::from_utf8_lossy(b).into_owned())
            .unwrap_or_default()
    }
    pub fn item(&self, ty: u32, name: &str) -> Option<&[u8]> {
        self.items
            .get(&(ty, name.to_string()))
            .map(|&(o, n)| &self.d[o..o + n])
    }
    pub fn names_of(&self, ty: u32) -> Vec<&str> {
        let mut v: Vec<&str> = self
            .items
            .keys()
            .filter(|k| k.0 == ty)
            .map(|k| k.1.as_str())
            .collect();
        v.sort();
        v
    }
}
