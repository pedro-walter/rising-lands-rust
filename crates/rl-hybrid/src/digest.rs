//! Digests by subsystem (P6-13, [`rl_game::digest`]) of a running game and of state dumps.
//!
//! * `RL_DIGEST=file` (lockstep runs only, as `RL_HASHES`) writes the digest of every owner at the end
//!   of each frame: a header line ([`header`]) with their names, then one line per frame, 16 hex digits
//!   an owner. Off, it costs one test per frame.
//! * [`Dump`] is the guest memory of an `RL_STATE_DUMP` file, and [`compare`] names what differs between
//!   two of them: owner, field, record and offset, then the bytes no field claims. The dumps may come
//!   from any two builds, of before P6-13 too (the frozen `p6-base`).

use crate::core::Core;
use crate::lockstep::{hashed_ranges, parse_dump};
use rl_game::digest::{Field, First, Memory, Owner, Source, digests, table::FIELDS};
use rl_mem::{HEAP_BASE, Mem};
use std::io::{BufWriter, Write};
use std::path::Path;

/// The first line of a digest file.
pub fn header() -> String {
    let names: Vec<&str> = Owner::ALL.iter().map(|o| o.name()).collect();
    format!("rl-digest 1 {}", names.join(" "))
}

/// `RL_DIGEST`: the open file.
pub struct Trace {
    out: BufWriter<std::fs::File>,
}

impl Trace {
    /// `None` unless `RL_DIGEST` is set.
    pub fn from_env() -> Result<Option<Trace>, String> {
        std::env::var_os("RL_DIGEST").map(|p| Trace::create(p.as_ref())).transpose()
    }

    /// A new digest file at `p`, with its header.
    pub fn create(p: &Path) -> Result<Trace, String> {
        let mut out = std::fs::File::create(p).map(BufWriter::new).map_err(|e| format!("{}: {e}", p.display()))?;
        writeln!(out, "{}", header()).map_err(|e| format!("{}: {e}", p.display()))?;
        Ok(Trace { out })
    }
}

/// The live heap blocks among the hashed ranges.
fn heap(ranges: &[(u32, u32)]) -> &[(u32, u32)] {
    &ranges[ranges.partition_point(|r| r.0 < HEAP_BASE)..]
}

/// The end of a frame: its line, if a file is open.
pub fn end_frame(c: &mut Core) {
    let Some(mut t) = c.digest.take() else { return };
    let ranges = hashed_ranges(c);
    let mem = Memory::new(c, heap(&ranges));
    // What structs own comes from them.
    let d = if c.bridge.is_owned() { digests(&First(&[c.bridge.state(), &mem])) } else { digests(&mem) };
    let line: Vec<String> = d.iter().map(|h| format!("{h:016x}")).collect();
    let _ = writeln!(t.out, "{}", line.join(" "));
    c.digest = Some(t);
}

/// A state dump as guest memory: what it does not hold reads as 0.
pub struct Dump {
    ranges: Vec<(u32, u32)>,
    bytes: Vec<Vec<u8>>,
}

impl Dump {
    pub fn parse(d: &[u8]) -> Result<Dump, String> {
        let mut r = parse_dump(d)?;
        r.sort_by_key(|r| r.0);
        Ok(Dump {
            ranges: r.iter().map(|(a, b)| (*a, a + b.len() as u32)).collect(),
            bytes: r.into_iter().map(|r| r.1).collect(),
        })
    }

    /// The hashed ranges `[lo, hi)`, in address order.
    pub fn ranges(&self) -> &[(u32, u32)] {
        &self.ranges
    }

    /// The live heap blocks.
    pub fn heap(&self) -> &[(u32, u32)] {
        heap(&self.ranges)
    }

    pub fn memory(&self) -> Memory<'_, Dump> {
        Memory::new(self, self.heap())
    }
}

impl Mem for Dump {
    fn rd_bytes(&self, addr: u32, out: &mut [u8]) {
        out.fill(0);
        let end = addr as u64 + out.len() as u64;
        let first = self.ranges.partition_point(|r| r.1 <= addr);
        for (i, &(lo, hi)) in self.ranges.iter().enumerate().skip(first).take_while(|(_, r)| (r.0 as u64) < end) {
            let (a, b) = (lo.max(addr), (hi as u64).min(end) as u32);
            out[(a - addr) as usize..(b - addr) as usize]
                .copy_from_slice(&self.bytes[i][(a - lo) as usize..(b - lo) as usize]);
        }
    }

    /// A dump is only read.
    fn wr_bytes(&mut self, _: u32, _: &[u8]) {}
}

/// A field that differs between two dumps.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Difference {
    pub field: &'static str,
    pub owner: Owner,
    /// The first byte that differs, in the canonical form, and where that is in the original's terms.
    pub at: u32,
    pub place: String,
    /// The canonical bytes there, up to eight, in each dump.
    pub bytes: [Vec<u8>; 2],
    /// How many bytes differ (a difference in length included).
    pub count: usize,
}

/// What differs between two states.
#[derive(Debug, Default)]
pub struct Comparison {
    /// The fields that differ, in the table's order.
    pub fields: Vec<Difference>,
    /// Differing bytes that no field claims: `[lo, hi)`, or the whole of a block that only one has.
    pub rest: Vec<(u32, u32)>,
    /// The heap blocks lie elsewhere in the second: those that no field claims are not compared.
    pub moved: bool,
}

impl Comparison {
    /// The owners that differ, each once.
    pub fn owners(&self) -> Vec<Owner> {
        let mut v: Vec<Owner> = self.fields.iter().map(|d| d.owner).collect();
        v.dedup();
        v
    }
}

/// Compares `f` in two sources.
pub fn compare_field(f: &'static Field, a: &dyn Source, b: &dyn Source) -> Option<Difference> {
    let (mut x, mut y) = (Vec::new(), Vec::new());
    a.canon(f, &mut x);
    b.canon(f, &mut y);
    let n = x.len().min(y.len());
    let at = x.iter().zip(&y).position(|(p, q)| p != q).or((x.len() != y.len()).then_some(n))?;
    let count = x.iter().zip(&y).filter(|(p, q)| p != q).count() + x.len().max(y.len()) - n;
    let bytes = [&x, &y].map(|v| v[at.min(v.len())..(at + 8).min(v.len())].to_vec());
    Some(Difference { field: f.name, owner: f.owner, at: at as u32, place: f.locate(at as u32), bytes, count })
}

/// Everything that differs between two dumps, addresses aside.
pub fn compare(a: &Dump, b: &Dump) -> Comparison {
    let (ma, mb) = (a.memory(), b.memory());
    let fields = FIELDS.iter().filter_map(|f| compare_field(f, &ma, &mb)).collect();
    // The rest has no name to go by but its address.
    let moved = !ma.same_places(&mb);
    let end = |d: &Dump| if moved { d.ranges.len() - d.heap().len() } else { d.ranges.len() };
    let (ra, rb) = (ma.rest(&a.ranges()[..end(a)]), mb.rest(&b.ranges()[..end(b)]));
    let mut rest = Vec::new();
    for &(lo, hi) in &ra {
        let (mut x, mut y) = (vec![0; (hi - lo) as usize], vec![0; (hi - lo) as usize]);
        a.rd_bytes(lo, &mut x);
        b.rd_bytes(lo, &mut y);
        for i in (0..x.len()).filter(|&i| x[i] != y[i]) {
            let p = lo + i as u32;
            match rest.last_mut() {
                Some((start, end)) if *start >= lo && p - *end < 16 => *end = p + 1,
                _ => rest.push((p, p + 1)),
            }
        }
    }
    // Blocks that only the second has.
    rest.extend(rb.iter().filter(|r| !ra.iter().any(|q| q.0 < r.1 && r.0 < q.1)));
    rest.sort_unstable();
    Comparison { fields, rest, moved }
}

#[cfg(test)]
#[path = "digest_tests.rs"]
mod tests;
