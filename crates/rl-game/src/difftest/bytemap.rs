//! [`ByteMap`]: a `BTreeMap<u32, u8>` stored in pages.
//!
//! The difftest holds a fixture's read set, its write set and what the port wrote as maps from
//! address to byte. A big fixture (a map pass reads hundreds of megabytes) made the per-byte
//! B-tree cost seconds and gigabytes; a page of 4 KiB with a bitmap of the bytes present holds
//! the same contents with one hash lookup per access and a byte of payload per byte.

use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};

/// Hashes a page number with one multiply: the keys are small integers, not attacker-chosen.
#[derive(Default)]
struct PageHasher(u64);

impl Hasher for PageHasher {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 = (self.0 << 8 | b as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15);
        }
    }

    fn write_u32(&mut self, n: u32) {
        self.0 = (n as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    }
}

const PAGE_BITS: u32 = 12;
const PAGE: usize = 1 << PAGE_BITS;

#[derive(Clone)]
struct Page {
    data: [u8; PAGE],
    /// Which bytes of `data` are present.
    set: [u64; PAGE / 64],
}

impl Page {
    fn new() -> Box<Page> {
        Box::new(Page { data: [0; PAGE], set: [0; PAGE / 64] })
    }

    fn has(&self, off: usize) -> bool {
        self.set[off / 64] >> (off % 64) & 1 != 0
    }
}

/// A map from address to byte, with the operations of `BTreeMap<u32, u8>` the difftest uses and
/// the same results (keys iterate in ascending order).
#[derive(Clone, Default)]
pub struct ByteMap {
    pages: HashMap<u32, Box<Page>, BuildHasherDefault<PageHasher>>,
}

fn split(a: u32) -> (u32, usize) {
    (a >> PAGE_BITS, (a as usize) & (PAGE - 1))
}

impl ByteMap {
    pub fn new() -> ByteMap {
        ByteMap::default()
    }

    /// The map of the bytes of `runs`, `(start, bytes)` (a later run wins where they overlap).
    pub fn from_runs(runs: &[(u32, Vec<u8>)]) -> ByteMap {
        let mut m = ByteMap::new();
        for (start, bytes) in runs {
            m.insert_run(*start, bytes);
        }
        m
    }

    /// Inserts `bytes` at `start`, `start + 1`, ... (wrapping like `u32::wrapping_add`).
    pub fn insert_run(&mut self, start: u32, bytes: &[u8]) {
        let mut a = start;
        let mut rest = bytes;
        while !rest.is_empty() {
            let (p, off) = split(a);
            let n = rest.len().min(PAGE - off);
            let page = self.pages.entry(p).or_insert_with(Page::new);
            page.data[off..off + n].copy_from_slice(&rest[..n]);
            // Bits off..off + n, a word at a time.
            let mut o = off;
            while o < off + n {
                let (w, b) = (o / 64, o % 64);
                let k = (64 - b).min(off + n - o);
                page.set[w] |= (u64::MAX >> (64 - k)) << b;
                o += k;
            }
            rest = &rest[n..];
            a = a.wrapping_add(n as u32);
        }
    }

    pub fn get(&self, a: &u32) -> Option<&u8> {
        let (p, off) = split(*a);
        let page = self.pages.get(&p)?;
        page.has(off).then(|| &page.data[off])
    }

    /// The bytes present in the page of `a`.
    pub fn page(&self, a: u32) -> PageBytes<'_> {
        PageBytes(self.pages.get(&split(a).0).map(|p| &**p))
    }

    pub fn insert(&mut self, a: u32, v: u8) {
        let (p, off) = split(a);
        let page = self.pages.entry(p).or_insert_with(Page::new);
        page.data[off] = v;
        page.set[off / 64] |= 1 << (off % 64);
    }

    pub fn remove(&mut self, a: &u32) {
        let (p, off) = split(*a);
        if let Some(page) = self.pages.get_mut(&p) {
            page.set[off / 64] &= !(1 << (off % 64));
            if page.set.iter().all(|&w| w == 0) {
                self.pages.remove(&p);
            }
        }
    }

    /// The addresses present, ascending.
    pub fn keys(&self) -> impl Iterator<Item = u32> + '_ {
        let mut pages: Vec<(&u32, &Box<Page>)> = self.pages.iter().collect();
        pages.sort_unstable_by_key(|x| *x.0);
        pages.into_iter().flat_map(|(&p, page)| {
            page.set.iter().enumerate().flat_map(move |(w, &bits)| {
                let base = (p << PAGE_BITS) | (w as u32 * 64);
                (0..64u32).filter(move |b| bits >> b & 1 != 0).map(move |b| base | b)
            })
        })
    }

    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        self.pages.is_empty()
    }
}

/// A page of a [`ByteMap`], found once for many bytes.
#[derive(Clone, Copy)]
pub struct PageBytes<'a>(Option<&'a Page>);

impl PageBytes<'_> {
    /// No byte of the page is in the map.
    pub fn is_absent(self) -> bool {
        self.0.is_none()
    }

    /// The byte at `a`, an address in the page.
    pub fn get(self, a: u32) -> Option<u8> {
        let off = split(a).1;
        self.0.filter(|p| p.has(off)).map(|p| p.data[off])
    }
}

/// `[addr, addr + len)` cut at the ends of pages: where each part starts, and which of the `len` bytes it is.
/// Addresses wrap.
pub fn by_page(addr: u32, len: usize) -> impl Iterator<Item = (u32, std::ops::Range<usize>)> {
    let mut done = 0;
    std::iter::from_fn(move || {
        let a = addr.wrapping_add(done as u32);
        let n = (PAGE - split(a).1).min(len - done);
        done += n;
        (n > 0).then_some((a, done - n..done))
    })
}

impl FromIterator<(u32, u8)> for ByteMap {
    fn from_iter<I: IntoIterator<Item = (u32, u8)>>(it: I) -> ByteMap {
        let mut m = ByteMap::new();
        for (a, v) in it {
            m.insert(a, v);
        }
        m
    }
}

/// The ascending union of two ascending address sequences, without repeats.
pub fn union(a: impl Iterator<Item = u32>, b: impl Iterator<Item = u32>) -> Vec<u32> {
    let (mut a, mut b) = (a.peekable(), b.peekable());
    let mut out = Vec::new();
    loop {
        let next = match (a.peek(), b.peek()) {
            (Some(&x), Some(&y)) => {
                if x <= y {
                    a.next();
                }
                if y <= x {
                    b.next();
                }
                x.min(y)
            }
            (Some(_), None) => a.next().expect("peeked"),
            (None, Some(_)) => b.next().expect("peeked"),
            (None, None) => return out,
        };
        out.push(next);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    /// A small deterministic generator (xorshift), enough to mix the operations.
    struct Gen(u64);

    impl Gen {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }
    }

    /// Random inserts, runs and removes (some across page boundaries and the top of the
    /// address space) agree with a `BTreeMap<u32, u8>`.
    #[test]
    fn matches_a_btreemap() {
        let mut g = Gen(0x9e37_79b9_7f4a_7c15);
        let mut m = ByteMap::new();
        let mut want: BTreeMap<u32, u8> = BTreeMap::new();
        let bases = [0u32, 0x0040_0ff0, 0x1149_2790, 0xffff_ffe0];
        for step in 0..20_000 {
            let r = g.next();
            let a = bases[(r % 4) as usize].wrapping_add((r >> 8) as u32 % 0x2100);
            let v = (r >> 40) as u8;
            match (r >> 50) % 4 {
                0 | 1 => {
                    m.insert(a, v);
                    want.insert(a, v);
                }
                2 => {
                    let n = (r >> 20) as usize % 300;
                    let bytes: Vec<u8> = (0..n).map(|k| v.wrapping_add(k as u8)).collect();
                    m.insert_run(a, &bytes);
                    for (k, b) in bytes.iter().enumerate() {
                        want.insert(a.wrapping_add(k as u32), *b);
                    }
                }
                _ => {
                    m.remove(&a);
                    want.remove(&a);
                }
            }
            let probe = bases[(r >> 3) as usize % 4].wrapping_add((r >> 30) as u32 % 0x2100);
            assert_eq!(m.get(&probe), want.get(&probe), "step {step}, {probe:#x}");
        }
        assert!(m.keys().eq(want.keys().copied()));
        assert!(want.iter().all(|(a, v)| m.get(a) == Some(v)));
        for a in want.keys().copied().collect::<Vec<_>>() {
            m.remove(&a);
        }
        assert!(m.is_empty() && m.keys().next().is_none());
    }

    #[test]
    fn runs_collect_and_union() {
        let m = ByteMap::from_runs(&[(0xfff, vec![1, 2, 3]), (0x1000, vec![9])]);
        assert_eq!(m.keys().collect::<Vec<_>>(), [0xfff, 0x1000, 0x1001]);
        assert_eq!((m.get(&0x1000), m.get(&0x1002)), (Some(&9), None));
        let c: ByteMap = [(5, 1), (3, 2)].into_iter().collect();
        assert_eq!(c.keys().collect::<Vec<_>>(), [3, 5]);
        assert_eq!(union([1, 3, 5].into_iter(), [2, 3, 6].into_iter()), [1, 2, 3, 5, 6]);
        assert_eq!(union([].into_iter(), [4].into_iter()), [4]);
    }
}
