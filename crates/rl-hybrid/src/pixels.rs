//! The shown picture, hashed without its address (P6-12, `docs/ORACLE.md`): the screen column of a
//! `.hashes` file is keyed by where the primary surface lies in guest memory, this is not.
//!
//! `RL_PIXEL_HASHES=file` writes `<frame> <hash>` lines. The hash chains [`pixel_hash`] of every
//! frame from the first, so that one line each [`BLOCK`] frames (and one at the last frame) covers
//! them all and the file stays small. `RL_PIXEL_BLOCK=1` writes every frame, to find where two runs
//! part; the hash of a frame number is the same whatever the block.

use crate::core::Core;
use crate::lockstep::{NO_SCREEN, hash_range, primary, with_bytes};
use std::io::Write;

/// Frames between two lines.
pub const BLOCK: u64 = 100;

/// The picture before presentation: the primary surface's size, its 8-bit pixels and the red,
/// green and blue of its palette's 256 entries (none attached: a marker). No address goes in.
pub fn pixel_hash(c: &Core) -> u64 {
    let Some((w, h, mem, pal)) = primary(c) else { return NO_SCREEN };
    let x = hash_range(0, w, &h.to_le_bytes());
    let x = with_bytes(c, mem, mem + w * h, &mut Vec::new(), |b| hash_range(x, 0, b));
    match pal {
        Some(e) => {
            let rgb: Vec<u8> = e.as_chunks::<4>().0.iter().flat_map(|p| [p[0], p[1], p[2]]).collect();
            hash_range(x, 1, &rgb)
        }
        None => hash_range(x, 2, &[]),
    }
}

/// The `RL_PIXEL_HASHES` file being written.
pub struct PixelLog {
    w: Box<dyn Write + Send>,
    block: u64,
    chain: u64,
    /// Frames hashed, and whether the last one has its line.
    frame: u64,
    written: bool,
}

impl PixelLog {
    pub fn new(w: Box<dyn Write + Send>, block: u64) -> PixelLog {
        PixelLog { w, block: block.max(1), chain: 0, frame: 0, written: true }
    }

    /// Adds the picture at the end of `frame`.
    pub fn add(&mut self, frame: u64, picture: u64) {
        self.chain = hash_range(self.chain, 0, &picture.to_le_bytes());
        self.frame = frame;
        self.written = false;
        if frame.is_multiple_of(self.block) {
            self.line();
        }
    }

    fn line(&mut self) {
        let _ = writeln!(self.w, "{} {:016x}", self.frame, self.chain);
        self.written = true;
    }

    /// The line of the last frame, if it has none yet.
    pub fn finish(&mut self) {
        if !self.written {
            self.line();
        }
        let _ = self.w.flush();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    #[derive(Clone, Default)]
    struct Sink(Arc<Mutex<Vec<u8>>>);

    impl Write for Sink {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    fn log(block: u64, pictures: &[u64]) -> Vec<String> {
        let s = Sink::default();
        let mut l = PixelLog::new(Box::new(s.clone()), block);
        for (i, p) in pictures.iter().enumerate() {
            l.add(i as u64 + 1, *p);
        }
        l.finish();
        l.finish();
        String::from_utf8(s.0.lock().unwrap().clone()).unwrap().lines().map(String::from).collect()
    }

    #[test]
    fn a_line_each_block_and_one_at_the_end() {
        let all = log(1, &[5, 6, 7, 8, 9]);
        assert_eq!(all.len(), 5);
        assert_eq!(log(2, &[5, 6, 7, 8, 9]), [all[1].clone(), all[3].clone(), all[4].clone()]);
        assert_eq!(log(2, &[5, 6]), [all[1].clone()]);
        // One frame that differs shows in every later line.
        let other = log(1, &[5, 0, 7, 8, 9]);
        assert_eq!(other[0], all[0]);
        assert!(all[1..].iter().zip(&other[1..]).all(|(a, b)| a != b));
    }
}
