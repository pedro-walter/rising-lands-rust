//! A digest per subsystem (P6-13): the hashed state cut up by who owns it, so that a difference
//! names its subsystem, and none of it depends on where the state lies.
//!
//! * [`table::FIELDS`] lists the state as [`Field`]s: a table of records or a single value, with its
//!   [`Owner`], its place in the original's memory and the offsets of the addresses it holds.
//! * A field's **canonical form** is the bytes the original keeps for it, in record order, with each
//!   address replaced by a [`stand_in`]: which field it points into and how far. The field's own
//!   address, the pointers that lead to its heap blocks and the blocks' order are not in it. A field
//!   whose block is not allocated is empty.
//! * Whatever can give the canonical form is a [`Source`]. [`Memory`] reads it at the original's
//!   addresses; a struct that owns the state writes the same bytes from its own fields, and both have
//!   the same digest. [`First`] puts a moved part over the memory.
//! * What no field claims is [`Memory::rest`]. Addresses of code and of constants stay as they are:
//!   they do not move with the state.
//!
//! The host side (`rl_hybrid::digest`) writes digests per frame and compares state dumps.

pub mod table;
#[cfg(test)]
mod tests;

use rl_mem::{HEAP_BASE, Mem, RecordField};

/// Who owns a field. The subsystems of part C of `docs/P6_PLAN.md` come first
/// ([`Owner::is_subsystem`]), then groups that no batch of part C moves.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[repr(u8)]
pub enum Owner {
    Rng,
    Projectiles,
    Messages,
    Minimap,
    Research,
    Sound,
    Economy,
    Players,
    Objectives,
    Map,
    Lists,
    Units,
    Buildings,
    Trade,
    Ai,
    Waves,
    // No subsystem of part C.
    Session,
    Interface,
    Network,
    Graphics,
    Text,
    Files,
    Shell,
    Runtime,
    Constants,
}

impl Owner {
    pub const ALL: [Owner; 25] = [
        Owner::Rng,
        Owner::Projectiles,
        Owner::Messages,
        Owner::Minimap,
        Owner::Research,
        Owner::Sound,
        Owner::Economy,
        Owner::Players,
        Owner::Objectives,
        Owner::Map,
        Owner::Lists,
        Owner::Units,
        Owner::Buildings,
        Owner::Trade,
        Owner::Ai,
        Owner::Waves,
        Owner::Session,
        Owner::Interface,
        Owner::Network,
        Owner::Graphics,
        Owner::Text,
        Owner::Files,
        Owner::Shell,
        Owner::Runtime,
        Owner::Constants,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Owner::Rng => "rng",
            Owner::Projectiles => "projectiles",
            Owner::Messages => "messages",
            Owner::Minimap => "minimap",
            Owner::Research => "research",
            Owner::Sound => "sound",
            Owner::Economy => "economy",
            Owner::Players => "players",
            Owner::Objectives => "objectives",
            Owner::Map => "map",
            Owner::Lists => "lists",
            Owner::Units => "units",
            Owner::Buildings => "buildings",
            Owner::Trade => "trade",
            Owner::Ai => "ai",
            Owner::Waves => "waves",
            Owner::Session => "session",
            Owner::Interface => "interface",
            Owner::Network => "network",
            Owner::Graphics => "graphics",
            Owner::Text => "text",
            Owner::Files => "files",
            Owner::Shell => "shell",
            Owner::Runtime => "runtime",
            Owner::Constants => "constants",
        }
    }

    /// Whether part C of the plan moves it.
    pub fn is_subsystem(self) -> bool {
        self < Owner::Session
    }

    /// Whether its digest is free of addresses: not the C library's, whose heap and tables are hashed
    /// as they are.
    pub fn is_address_free(self) -> bool {
        self != Owner::Runtime
    }
}

/// Where the original keeps a [`Field`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    /// In the image, at this address.
    At(u32),
    /// In the heap block that the dword at this address points to.
    Block(u32),
    /// In `n` heap blocks, `count` records in each: `at` holds `n` pointers.
    Blocks { at: u32, n: u32 },
    /// As [`Place::Blocks`], the pointers in a heap block that the dword at `ptr` points to.
    Rows { ptr: u32, n: u32 },
    /// Pictures: the dword at this address points to a header (a count word, a pointer at +4 to that
    /// many pointers to picture records). The canonical form is the 8 bytes of each record (width,
    /// height, size) and then its pixel block (record pointer at +8); a missing picture is left out.
    Pictures(u32),
}

/// A part of the state: `count` records of `stride` bytes.
#[derive(Clone, Copy, Debug)]
pub struct Field {
    pub owner: Owner,
    /// Unique; part of the digest, and of the stand-in of an address that points here.
    pub name: &'static str,
    pub place: Place,
    pub stride: u32,
    /// Records, in each block if there are several. 0: the whole of each block (its size is a
    /// multiple of 16).
    pub count: u32,
    /// Offsets in a record of the dwords that hold addresses.
    pub refs: &'static [u32],
    /// The names of a record's fields, to say where a difference is.
    pub parts: &'static [RecordField],
}

impl Field {
    const fn new(owner: Owner, name: &'static str, place: Place, stride: u32, count: u32) -> Field {
        Field { owner, name, place, stride, count, refs: &[], parts: &[] }
    }

    const fn refs(mut self, refs: &'static [u32]) -> Field {
        self.refs = refs;
        self
    }

    const fn parts(mut self, parts: &'static [RecordField]) -> Field {
        self.parts = parts;
        self
    }

    /// The field called `name`.
    pub fn named(name: &str) -> Option<&'static Field> {
        table::FIELDS.iter().find(|f| f.name == name)
    }

    /// Where byte `at` of the canonical form is: `record 5 state` and what of it is known.
    pub fn locate(&self, at: u32) -> String {
        let (i, off) = (at / self.stride, at % self.stride);
        // The smallest named part around the byte.
        let part = self.parts.iter().filter(|p| (p.off..p.off + p.size).contains(&off)).min_by_key(|p| p.size);
        let mut s = if matches!(self.place, Place::Pictures(_)) || self.count == 0 {
            return format!("+{at:#x}");
        } else if self.count == 1 && !matches!(self.place, Place::Blocks { .. } | Place::Rows { .. }) {
            String::new()
        } else {
            format!("record {i} ")
        };
        if let Some(p) = part {
            s += p.name;
            s.push(' ');
        }
        s + &format!("+{off:#x}")
    }
}

/// What stands for an address that is not in the state: of a host object, or of freed memory.
pub const UNRESOLVED: u32 = 0xa11e_0000;

/// What stands for an address in the canonical form: byte `at` of the canonical form of the field
/// called `field`. (0 and -1, which mean "none", stay as they are.)
pub const fn stand_in(field: &str, at: u32) -> u32 {
    let b = field.as_bytes();
    let mut h = 0x811c_9dc5u32;
    let mut i = 0;
    while i < b.len() {
        h = (h ^ b[i] as u32).wrapping_mul(0x0100_0193);
        i += 1;
    }
    h.wrapping_add(at)
}

/// The state, wherever it is kept.
pub trait Source {
    /// Appends the canonical form of `f` to `out`; false, and nothing appended, if this source does
    /// not hold the field.
    fn canon(&self, f: &Field, out: &mut Vec<u8>) -> bool;
}

/// The first of these sources that holds a field gives it: owned structs, then the memory for
/// what has not moved.
pub struct First<'a>(pub &'a [&'a dyn Source]);

impl Source for First<'_> {
    fn canon(&self, f: &Field, out: &mut Vec<u8>) -> bool {
        self.0.iter().any(|s| s.canon(f, out))
    }
}

const K: u64 = 0x9e37_79b9_7f4a_7c15;

/// One step of the digest: a bijection of `h` for a fixed `w`.
fn mix(h: u64, w: u64) -> u64 {
    (h ^ w).wrapping_mul(K).rotate_left(29)
}

/// The digest of a run of bytes and its length: four lanes of 8-byte words, integer arithmetic only,
/// the same on every host.
pub fn hash(bytes: &[u8]) -> u64 {
    let start = mix(K, bytes.len() as u64);
    let mut l = [1u64, 2, 3, 4].map(|i| mix(start, i));
    let (blocks, rest) = bytes.as_chunks::<32>();
    for b in blocks {
        let (w, _) = b.as_chunks::<8>();
        for i in 0..4 {
            l[i] = mix(l[i], u64::from_le_bytes(w[i]));
        }
    }
    for (i, c) in rest.chunks(8).enumerate() {
        let mut w = [0; 8];
        w[..c.len()].copy_from_slice(c);
        l[i] = mix(l[i], u64::from_le_bytes(w));
    }
    l.iter().fold(start, |h, &x| mix(h, x))
}

/// The digest of one field: of its canonical form.
pub fn field_digest(src: &dyn Source, f: &Field) -> u64 {
    let mut b = Vec::new();
    field_digest_in(src, f, &mut b)
}

fn field_digest_in(src: &dyn Source, f: &Field, buf: &mut Vec<u8>) -> u64 {
    buf.clear();
    src.canon(f, buf);
    hash(buf)
}

/// The digest of every owner, in the order of [`Owner::ALL`]: over its fields' names and digests, in
/// the table's order. It changes with the table, so only digests made with the same table compare.
pub fn digests(src: &dyn Source) -> [u64; Owner::ALL.len()] {
    let mut out = [K; Owner::ALL.len()];
    let mut buf = Vec::new();
    for f in table::FIELDS {
        let h = &mut out[f.owner as usize];
        *h = mix(mix(*h, stand_in(f.name, 0) as u64), field_digest_in(src, f, &mut buf));
    }
    out
}

/// The digest of one owner, as in [`digests`].
pub fn owner_digest(src: &dyn Source, owner: Owner) -> u64 {
    let mut buf = Vec::new();
    table::FIELDS
        .iter()
        .filter(|f| f.owner == owner)
        .fold(K, |h, f| mix(mix(h, stand_in(f.name, 0) as u64), field_digest_in(src, f, &mut buf)))
}

/// A run of guest memory that a field claims.
enum Piece {
    /// `[lo, hi)`, part of the canonical form.
    Data(u32, u32),
    /// `[lo, hi)`: pointers and counts that only lead to the data.
    Link(u32, u32),
}

/// Where a run of guest memory is in the canonical form of a field.
#[derive(Clone, Copy, Debug)]
struct Extent {
    lo: u32,
    hi: u32,
    /// Index in [`table::FIELDS`].
    field: usize,
    at: u32,
}

/// The state at the original's addresses.
pub struct Memory<'a, M: Mem + ?Sized> {
    mem: &'a M,
    /// The live heap blocks `[lo, hi)`, in address order.
    blocks: &'a [(u32, u32)],
    /// The data of every field, in address order.
    extents: Vec<Extent>,
    /// The pointers that lead to it.
    links: Vec<(u32, u32)>,
}

impl<'a, M: Mem + ?Sized> Memory<'a, M> {
    /// `blocks`: the live heap blocks `[lo, hi)`, sorted.
    pub fn new(mem: &'a M, blocks: &'a [(u32, u32)]) -> Memory<'a, M> {
        let mut m = Memory { mem, blocks, extents: Vec::new(), links: Vec::new() };
        for (field, f) in table::FIELDS.iter().enumerate() {
            let mut at = 0;
            for p in m.pieces(f) {
                match p {
                    Piece::Data(lo, hi) => {
                        m.extents.push(Extent { lo, hi, field, at });
                        at += hi - lo;
                    }
                    Piece::Link(lo, hi) => m.links.push((lo, hi)),
                }
            }
        }
        m.extents.sort_unstable_by_key(|e| e.lo);
        m
    }

    /// The live heap block that starts at `p`.
    fn block(&self, p: u32) -> Option<(u32, u32)> {
        self.blocks.binary_search_by_key(&p, |b| b.0).ok().map(|i| self.blocks[i])
    }

    fn pieces(&self, f: &Field) -> Vec<Piece> {
        pieces(self.mem, &|p| self.block(p), f)
    }

    /// Whether the two memories keep their fields at the same addresses.
    pub fn same_places<N: Mem + ?Sized>(&self, other: &Memory<'_, N>) -> bool {
        let places = |e: &[Extent]| -> Vec<(u32, u32)> { e.iter().map(|e| (e.lo, e.hi)).collect() };
        places(&self.extents) == places(&other.extents)
    }

    /// The field that holds the byte at `p`, and where in its canonical form.
    pub fn resolve(&self, p: u32) -> Option<(&'static Field, u32)> {
        let i = self.extents.partition_point(|e| e.lo <= p);
        let e = self.extents[..i].last().filter(|e| p < e.hi)?;
        Some((&table::FIELDS[e.field], e.at + (p - e.lo)))
    }

    /// The stand-in of the address `p`.
    fn stand_in(&self, p: u32) -> u32 {
        match (p, self.resolve(p)) {
            (0 | u32::MAX, _) => p,
            (_, Some((f, at))) => stand_in(f.name, at),
            (HEAP_BASE.., None) => UNRESOLVED,
            // Code and constants of the exe.
            (_, None) => p,
        }
    }

    /// The addresses in `f` that no field holds: the byte offset in its canonical form, and the address.
    pub fn unresolved(&self, f: &Field) -> Vec<(u32, u32)> {
        let raw = self.raw(f);
        let hit = |at: usize| {
            let p = dword(&raw, at);
            self.stand_in(p) == UNRESOLVED && p != UNRESOLVED
        };
        ref_places(f, raw.len()).filter(|&at| hit(at)).map(|at| (at as u32, dword(&raw, at))).collect()
    }

    /// The dwords of `f` that hold the address of a live heap block and are not listed in
    /// [`Field::refs`]: an address that would be hashed as it is, or a number that looks like one.
    pub fn suspects(&self, f: &Field) -> Vec<(u32, u32)> {
        if matches!(f.place, Place::Pictures(_)) {
            return Vec::new();
        }
        let raw = self.raw(f);
        let listed: Vec<usize> = ref_places(f, raw.len()).collect();
        (0..raw.len() / 4)
            .map(|i| i * 4)
            .filter(|at| listed.binary_search(at).is_err() && self.block(dword(&raw, *at)).is_some())
            .map(|at| (at as u32, dword(&raw, at)))
            .collect()
    }

    /// The bytes of `f` as they are in memory, addresses included.
    fn raw(&self, f: &Field) -> Vec<u8> {
        let mut out = Vec::new();
        self.append(f, &mut out);
        out
    }

    fn append(&self, f: &Field, out: &mut Vec<u8>) {
        for p in self.pieces(f) {
            if let Piece::Data(lo, hi) = p {
                let at = out.len();
                out.resize(at + (hi - lo) as usize, 0);
                self.mem.rd_bytes(lo, &mut out[at..]);
            }
        }
    }

    /// What `f` claims, `[lo, hi)`: its data and the pointers that lead to it.
    pub fn claims(&self, f: &Field) -> Vec<(u32, u32)> {
        self.pieces(f)
            .iter()
            .map(|p| match *p {
                Piece::Data(lo, hi) | Piece::Link(lo, hi) => (lo, hi),
            })
            .collect()
    }

    /// The parts of `ranges` (sorted, `[lo, hi)`) that no field claims.
    pub fn rest(&self, ranges: &[(u32, u32)]) -> Vec<(u32, u32)> {
        let mut taken: Vec<(u32, u32)> = self.extents.iter().map(|e| (e.lo, e.hi)).collect();
        taken.extend(&self.links);
        taken.sort_unstable();
        let mut out = Vec::new();
        let mut t = 0;
        for &(lo, hi) in ranges {
            let mut at = lo;
            while t < taken.len() && taken[t].0 < hi {
                let (a, b) = taken[t];
                if a > at {
                    out.push((at, a));
                }
                at = at.max(b);
                if b > hi {
                    break;
                }
                t += 1;
            }
            if at < hi {
                out.push((at, hi));
            }
        }
        out
    }
}

/// The memory of `f`. `block`: the live heap block that starts at an address.
fn pieces<M: Mem + ?Sized>(mem: &M, block: &dyn Fn(u32) -> Option<(u32, u32)>, f: &Field) -> Vec<Piece> {
    let mut v = Vec::new();
    let len = f.stride * f.count;
    let data = |v: &mut Vec<Piece>, ptr: u32| {
        v.push(Piece::Link(ptr, ptr + 4));
        if let Some((lo, hi)) = block(mem.rd32(ptr)) {
            v.push(Piece::Data(lo, if len == 0 { hi } else { hi.min(lo + len) }));
        }
    };
    match f.place {
        Place::At(lo) => v.push(Piece::Data(lo, lo + len)),
        Place::Block(ptr) => data(&mut v, ptr),
        Place::Blocks { at, n } => (0..n).for_each(|i| data(&mut v, at + i * 4)),
        Place::Rows { ptr, n } => {
            v.push(Piece::Link(ptr, ptr + 4));
            if let Some((lo, hi)) = block(mem.rd32(ptr)) {
                (0..n.min((hi - lo) / 4)).for_each(|i| data(&mut v, lo + i * 4));
            }
        }
        Place::Pictures(ptr) => {
            v.push(Piece::Link(ptr, ptr + 4));
            let Some((head, _)) = block(mem.rd32(ptr)) else { return v };
            v.push(Piece::Link(head, head + 8));
            let Some((lo, hi)) = block(mem.rd32(head + 4)) else { return v };
            let n = (mem.rd16(head) as u32).min((hi - lo) / 4);
            for at in (lo..lo + n * 4).step_by(4) {
                v.push(Piece::Link(at, at + 4));
                let Some((rec, _)) = block(mem.rd32(at)) else { continue };
                v.push(Piece::Data(rec, rec + 8));
                v.push(Piece::Link(rec + 8, rec + 12));
                if let Some((lo, hi)) = block(mem.rd32(rec + 8)) {
                    v.push(Piece::Data(lo, hi));
                }
            }
        }
    }
    v
}

/// Where the bytes of `f` are, `[lo, hi)`, in the order of its canonical form. `block`: the live heap
/// block that starts at an address.
pub fn data_ranges<M: Mem + ?Sized>(mem: &M, block: &dyn Fn(u32) -> Option<(u32, u32)>, f: &Field) -> Vec<(u32, u32)> {
    let data = |p| match p {
        Piece::Data(lo, hi) => Some((lo, hi)),
        Piece::Link(..) => None,
    };
    pieces(mem, block, f).into_iter().filter_map(data).collect()
}

fn dword(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(b[at..at + 4].try_into().expect("four bytes"))
}

/// Where the addresses are in `len` bytes of `f`.
fn ref_places(f: &Field, len: usize) -> impl Iterator<Item = usize> + '_ {
    let n = if f.refs.is_empty() { 0 } else { len / f.stride as usize };
    (0..n).flat_map(move |i| f.refs.iter().map(move |r| i * f.stride as usize + *r as usize))
}

impl<M: Mem + ?Sized> Source for Memory<'_, M> {
    fn canon(&self, f: &Field, out: &mut Vec<u8>) -> bool {
        let start = out.len();
        self.append(f, out);
        let b = &mut out[start..];
        for at in ref_places(f, b.len()) {
            let v = self.stand_in(dword(b, at));
            b[at..at + 4].copy_from_slice(&v.to_le_bytes());
        }
        true
    }
}
