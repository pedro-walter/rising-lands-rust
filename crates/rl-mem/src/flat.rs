//! [`Flat`]: guest memory as plain byte vectors, for tests and pure mode (P5).

use std::error::Error;
use std::path::Path;

use crate::{HEAP_BASE, HEAP_SIZE, IMAGE_BASE, IMAGE_END, Mem, STACK_SIZE, STACK_TOP};

/// The heap vector grows in steps of this many bytes.
const HEAP_STEP: usize = 0x1_0000;

/// Guest memory without an emulator: the image window `IMAGE_BASE..IMAGE_END` (exe image plus
/// the zero pages after it), the stack and the heap window. The heap is stored only up to the
/// highest byte written so far; the rest of the window reads as 0. Everything else is unmapped
/// (crate doc: reads give 0, writes are dropped).
#[derive(Clone)]
pub struct Flat {
    image: Vec<u8>,
    stack: Vec<u8>,
    heap: Vec<u8>,
}

impl Default for Flat {
    fn default() -> Flat {
        Flat::new()
    }
}

impl std::fmt::Debug for Flat {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Flat").field("heap_len", &self.heap.len()).finish_non_exhaustive()
    }
}

enum Region {
    Image,
    Stack,
    Heap,
}

impl Flat {
    /// All-zero memory.
    pub fn new() -> Flat {
        Flat {
            image: vec![0; (IMAGE_END - IMAGE_BASE) as usize],
            stack: vec![0; STACK_SIZE as usize],
            heap: Vec::new(),
        }
    }

    /// Memory holding the sections of the PE32 at `path` (the original data image, with none of
    /// `rl-hybrid`'s code patches).
    pub fn from_exe(path: &Path) -> Result<Flat, Box<dyn Error>> {
        Flat::from_exe_bytes(&std::fs::read(path)?)
    }

    /// As [`Flat::from_exe`], from the file's bytes.
    pub fn from_exe_bytes(exe: &[u8]) -> Result<Flat, Box<dyn Error>> {
        Flat::from_image(&crate::pe::load(exe)?)
    }

    /// Memory holding a loaded image. Every chunk must lie inside the image window.
    pub fn from_image(img: &crate::pe::Image) -> Result<Flat, Box<dyn Error>> {
        let mut m = Flat::new();
        for (a, d) in &img.chunks {
            let end = *a as u64 + d.len() as u64;
            if *a < IMAGE_BASE || end > IMAGE_END as u64 {
                return Err(format!("section at {a:#x} (+{:#x}) is outside the image window", d.len()).into());
            }
            m.wr_bytes(*a, d);
        }
        Ok(m)
    }

    /// Bytes of the heap window stored so far (a multiple of 64 KiB).
    pub fn heap_len(&self) -> usize {
        self.heap.len()
    }

    /// The region holding `a`: which one, the offset in it, and the bytes left to its end.
    fn locate(a: u32) -> Option<(Region, usize, usize)> {
        let within = |base: u32, size: u32| a.checked_sub(base).filter(|o| *o < size).map(|o| (o, size - o));
        if let Some((o, n)) = within(IMAGE_BASE, IMAGE_END - IMAGE_BASE) {
            return Some((Region::Image, o as usize, n as usize));
        }
        if let Some((o, n)) = within(STACK_TOP - STACK_SIZE, STACK_SIZE) {
            return Some((Region::Stack, o as usize, n as usize));
        }
        within(HEAP_BASE, HEAP_SIZE).map(|(o, n)| (Region::Heap, o as usize, n as usize))
    }

    /// Bytes from `a` up to the start of the next region (or to the end of the address space).
    fn gap(a: u32) -> usize {
        let next = [IMAGE_BASE, STACK_TOP - STACK_SIZE, HEAP_BASE].into_iter().filter(|b| *b > a).min();
        (next.map_or(1u64 << 32, u64::from) - a as u64) as usize
    }
}

impl Mem for Flat {
    fn rd_bytes(&self, addr: u32, out: &mut [u8]) {
        let mut done = 0;
        while done < out.len() {
            let a = addr.wrapping_add(done as u32);
            let want = out.len() - done;
            let dst = &mut out[done..];
            let n = match Flat::locate(a) {
                Some((r, o, left)) => {
                    let n = want.min(left);
                    let src = match r {
                        Region::Image => &self.image[..],
                        Region::Stack => &self.stack[..],
                        Region::Heap => &self.heap[..],
                    };
                    let have = src.len().saturating_sub(o).min(n);
                    if have > 0 {
                        dst[..have].copy_from_slice(&src[o..o + have]);
                    }
                    dst[have..n].fill(0);
                    n
                }
                None => {
                    let n = want.min(Flat::gap(a));
                    dst[..n].fill(0);
                    n
                }
            };
            done += n;
        }
    }

    fn wr_bytes(&mut self, addr: u32, data: &[u8]) {
        let mut done = 0;
        while done < data.len() {
            let a = addr.wrapping_add(done as u32);
            let want = data.len() - done;
            let src = &data[done..];
            let n = match Flat::locate(a) {
                Some((r, o, left)) => {
                    let n = want.min(left);
                    let dst = match r {
                        Region::Image => &mut self.image,
                        Region::Stack => &mut self.stack,
                        Region::Heap => {
                            if self.heap.len() < o + n {
                                let len = (o + n).div_ceil(HEAP_STEP) * HEAP_STEP;
                                self.heap.resize(len.min(HEAP_SIZE as usize), 0);
                            }
                            &mut self.heap
                        }
                    };
                    dst[o..o + n].copy_from_slice(&src[..n]);
                    n
                }
                None => want.min(Flat::gap(a)),
            };
            done += n;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn regions_read_and_write() {
        let mut m = Flat::new();
        for a in [IMAGE_BASE, IMAGE_END - 4, STACK_TOP - STACK_SIZE, STACK_TOP - 4, HEAP_BASE, HEAP_BASE + 0x12_3456] {
            assert_eq!(m.rd32(a), 0, "{a:#x}");
            m.wr32(a, a ^ 0x5a5a_5a5a);
            assert_eq!(m.rd32(a), a ^ 0x5a5a_5a5a, "{a:#x}");
        }
    }

    #[test]
    fn unmapped_reads_zero_and_drops_writes() {
        let mut m = Flat::new();
        for a in [0, IMAGE_BASE - 4, IMAGE_END, STACK_TOP, HEAP_BASE - 4, HEAP_BASE + HEAP_SIZE, 0xffff_fff0] {
            m.wr32(a, 0xdead_beef);
            assert_eq!(m.rd32(a), 0, "{a:#x}");
        }
        assert_eq!(m.heap_len(), 0);
    }

    #[test]
    fn straddling_accesses_keep_the_mapped_bytes() {
        let mut m = Flat::new();
        // Image end: the two low bytes land, the two high ones are dropped.
        m.wr32(IMAGE_END - 2, 0x1122_3344);
        assert_eq!(m.rd32(IMAGE_END - 2), 0x3344);
        assert_eq!(m.rd16(IMAGE_END - 2), 0x3344);
        // Into the image from below.
        m.wr32(IMAGE_BASE - 1, 0xaabb_ccdd);
        assert_eq!(m.rd32(IMAGE_BASE), 0x00aa_bbcc);
        assert_eq!(m.rd32(IMAGE_BASE - 1), 0xaabb_cc00);
        // Wrapping round the top of the address space.
        m.wr32(0xffff_fffe, 0x0102_0304);
        assert_eq!(m.rd32(0xffff_fffe), 0);
        // A long read across a gap.
        m.wr8(STACK_TOP - 1, 0x77);
        m.wr8(HEAP_BASE, 0x88);
        let mut b = vec![0xff; (HEAP_BASE - STACK_TOP + 2) as usize];
        m.rd_bytes(STACK_TOP - 1, &mut b);
        assert_eq!((b[0], b[b.len() - 1]), (0x77, 0x88));
        assert!(b[1..b.len() - 1].iter().all(|x| *x == 0));
    }

    #[test]
    fn heap_grows_on_write_only() {
        let mut m = Flat::new();
        assert_eq!(m.rd32(HEAP_BASE + 0x10_0000), 0);
        assert_eq!(m.heap_len(), 0);
        m.wr8(HEAP_BASE + 0x1_0000, 1);
        assert_eq!(m.heap_len(), 0x2_0000);
        // Past the stored part, inside the window: zeros.
        assert_eq!(m.rd32(HEAP_BASE + 0x1_fffe), 0);
        let mut b = [0xff; 8];
        m.rd_bytes(HEAP_BASE + 0x1_fffc, &mut b);
        assert_eq!(b, [0; 8]);
        m.wr32(HEAP_BASE + HEAP_SIZE - 2, 0xffff_ffff);
        assert_eq!(m.heap_len(), HEAP_SIZE as usize);
        assert_eq!(m.rd32(HEAP_BASE + HEAP_SIZE - 2), 0xffff);
    }

    #[test]
    fn from_exe_maps_the_sections() {
        let exe = crate::pe::testing::exe(&[0x90, 0xc3], &["Foo"]);
        let m = Flat::from_exe_bytes(&exe).unwrap();
        assert_eq!(&[m.rd8(0x40_0000), m.rd8(0x40_0001)], b"MZ");
        assert_eq!(m.rd16(0x40_1000), 0xc390);
        // The import thunk (RVA 0x2200) as the file has it: unpatched.
        assert_eq!(m.rd32(crate::pe::testing::slot(0)), 0x2200);
        assert_eq!(m.rd32(0x40_3000), 0);
        let dir = std::env::temp_dir().join(format!("rl-mem-flat-{}", std::process::id()));
        std::fs::write(&dir, &exe).unwrap();
        let f = Flat::from_exe(&dir).unwrap();
        std::fs::remove_file(&dir).unwrap();
        assert_eq!(f.rd16(0x40_1000), 0xc390);
        assert!(Flat::from_exe_bytes(b"ZM").is_err());
    }

    #[test]
    fn from_image_rejects_chunks_outside_the_window() {
        let img = crate::pe::Image {
            base: 0x1000_0000,
            size: 0x1000,
            entry: 0,
            chunks: vec![(0x1000_0000, vec![1])],
            imports: vec![],
        };
        assert!(Flat::from_image(&img).unwrap_err().to_string().contains("outside the image window"));
    }
}
