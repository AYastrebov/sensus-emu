//! The unit's screen as the machine paints it for the panel: OUT/screen.map, a file both programs map into their
//! memory (machine/ihu_du.h, IHU_SCREEN). Words 0 to 4: a mark, width, height, a count that is odd while a picture
//! is being painted, and a count of ours: the machine paints only while it goes up. The pixels start at byte 4096.
use std::os::fd::AsRawFd;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{fence, AtomicU32, Ordering};

const MAGIC: u32 = 0x5355_4849;
const PIXELS: usize = 1024; // in words

pub struct Screen {
    file: PathBuf,
    inode: u64,
    words: *mut u32,
    len: usize, // in bytes
    pub w: u32,
    pub h: u32,
    seen: u32,
}
// the memory is a file's, valid in any thread until it is unmapped in drop()
unsafe impl Send for Screen {}

impl Screen {
    /// None: no machine has made the file yet (or it is one built before there was such a file)
    pub fn open(out: &Path) -> Option<Screen> {
        let file = out.join("screen.map");
        let f = std::fs::OpenOptions::new().read(true).write(true).open(&file).ok()?;
        let m = f.metadata().ok()?;
        let len = m.len() as usize;
        if len <= PIXELS * 4 {
            return None;
        }
        let p = unsafe { libc::mmap(std::ptr::null_mut(), len, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_SHARED, f.as_raw_fd(), 0) };
        if p == libc::MAP_FAILED {
            return None;
        }
        let mut s = Screen { file, inode: m.ino(), words: p as *mut u32, len, w: 0, h: 0, seen: 0 };
        (s.w, s.h) = (s.word(1).load(Ordering::Acquire), s.word(2).load(Ordering::Acquire));
        let fits = (1..=4096).contains(&s.w) && (1..=4096).contains(&s.h) && (PIXELS + (s.w * s.h) as usize) * 4 <= len;
        (s.word(0).load(Ordering::Acquire) == MAGIC && fits).then_some(s)
    }
    fn word(&self, i: usize) -> &AtomicU32 {
        unsafe { AtomicU32::from_ptr(self.words.add(i)) }
    }
    /// still the file that lies there: a new run makes a new one
    pub fn current(&self) -> bool {
        std::fs::metadata(&self.file).is_ok_and(|m| m.ino() == self.inode)
    }
    /// somebody looks: to be said more often than once a second
    pub fn ask(&self) {
        // 0 is "never asked"
        if self.word(4).fetch_add(1, Ordering::AcqRel) == u32::MAX {
            self.word(4).store(1, Ordering::Release);
        }
    }
    /// another picture than the last one taken is there, or on its way
    pub fn changed(&self) -> bool {
        self.word(3).load(Ordering::Acquire) != self.seen
    }
    /// the picture as R, G, B, 255, if it is another one than the last and whole
    pub fn take(&mut self, to: &mut [u8]) -> bool {
        let n = (self.w * self.h) as usize;
        let seq = self.word(3).load(Ordering::Acquire);
        if seq == self.seen || seq % 2 == 1 || to.len() != n * 4 {
            return false;
        }
        let from = unsafe { self.words.add(PIXELS) };
        for (i, o) in to.chunks_exact_mut(4).enumerate() {
            let p = unsafe { from.add(i).read_volatile() };
            o.copy_from_slice(&[(p >> 16) as u8, (p >> 8) as u8, p as u8, 255]);
        }
        fence(Ordering::Acquire);
        if self.word(3).load(Ordering::Relaxed) != seq {
            return false; // painted over while we read: the next one is on its way
        }
        self.seen = seq;
        true
    }
}
impl Drop for Screen {
    fn drop(&mut self) {
        unsafe { libc::munmap(self.words as *mut libc::c_void, self.len) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_picture_is_taken_once_and_only_whole() {
        let t = std::env::temp_dir().join(format!("ihu-screen-test-{}", std::process::id()));
        std::fs::create_dir_all(&t).unwrap();
        let file = t.join("screen.map");
        assert!(Screen::open(&t).is_none(), "no file");
        std::fs::write(&file, vec![0u8; 4096 + 2 * 4]).unwrap();
        assert!(Screen::open(&t).is_none(), "no mark yet");
        let mut words = vec![0u32; PIXELS + 2];
        (words[0], words[1], words[2], words[3]) = (MAGIC, 2, 1, 2);
        (words[PIXELS], words[PIXELS + 1]) = (0xff01_0203, 0xff0a_0b0c);
        let bytes = |w: &[u32]| w.iter().flat_map(|w| w.to_ne_bytes()).collect::<Vec<u8>>();
        std::fs::write(&file, bytes(&words)).unwrap();
        let mut s = Screen::open(&t).unwrap();
        let mut p = [0u8; 8];
        assert!(s.take(&mut p) && p == [1, 2, 3, 255, 10, 11, 12, 255]);
        assert!(!s.take(&mut p), "the same one again");
        s.word(3).store(3, Ordering::SeqCst);
        assert!(!s.take(&mut p), "being painted");
        s.word(3).store(4, Ordering::SeqCst);
        assert!(s.take(&mut p));
        s.ask();
        assert_eq!(s.word(4).load(Ordering::SeqCst), 1);
        assert!(s.current());
        std::fs::remove_file(&file).unwrap();
        assert!(!s.current(), "the next run's file is another one");
        // a size that does not fit into the file is not believed
        words[2] = 4000;
        std::fs::write(&file, bytes(&words)).unwrap();
        assert!(Screen::open(&t).is_none());
        let _ = std::fs::remove_dir_all(&t);
    }
}
