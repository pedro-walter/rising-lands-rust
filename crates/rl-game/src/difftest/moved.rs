//! The bridge ([`crate::bridge`]) of one fixture: the state that structs own, taken from the bytes the
//! original read, and put back as writes at the original's places (P6-16).
//!
//! A fixture holds only what the original's call touched, so three things differ from the game's bridge:
//!
//! * **Bytes the original did not read** are filled in ([`FILLS`]). No access to a struct can be watched, so
//!   a port that uses such a byte is found by its results: a fixture that passes with one filling runs again
//!   with the other ([`super::run`]), and the two cannot both agree with the original.
//! * **A heap block whose pointer the original did not read** gets an address of its own ([`UNKNOWN`]) and
//!   unknown bytes. When a register holds an address into it, `Ctx::reference` puts the block there: the
//!   first record is then the one the address points into.
//! * The struct is filled at its first use: a port that uses none costs nothing.
//!
//! While the structs have the truth, an access of a field's old place is an error ([`Moved::guard`]).

use super::bytemap::{ByteMap, by_page};
use crate::bridge::{PARTS, PATTERN, Ref, State, reference};
use crate::digest::{self, Field, Place};
use crate::port::Mem;
use std::cell::{Cell, OnceCell, RefCell};

/// What stands for bytes the original did not read, in the first run and in the second.
pub const FILLS: [u8; 2] = [PATTERN, !PATTERN];

/// Where blocks lie that the fixture gives no address for: no guest memory is there.
const UNKNOWN: u32 = 0xc000_0000;

/// A field's heap block, `[lo, hi)`, and the dword that points to it.
#[derive(Clone, Copy, Debug)]
struct Block {
    ptr: u32,
    lo: u32,
    hi: u32,
    field: &'static Field,
}

/// The memory of a fixture: what the port wrote, then the entry's bytes, then the filling.
struct View<'a> {
    initial: &'a ByteMap,
    written: &'a ByteMap,
    blocks: &'a [Block],
    fill: u8,
    /// Set when a byte is not known.
    unknown: &'a Cell<bool>,
}

impl View<'_> {
    fn get(&self, a: u32) -> Option<u8> {
        self.written.get(&a).or_else(|| self.initial.get(&a)).copied()
    }

    /// The dword at `at`, if the fixture has all of it.
    fn known(&self, at: u32) -> Option<u32> {
        let mut b = [0; 4];
        for (i, b) in b.iter_mut().enumerate() {
            *b = self.get(at.wrapping_add(i as u32))?;
        }
        Some(u32::from_le_bytes(b))
    }
}

impl Mem for View<'_> {
    fn rd_bytes(&self, addr: u32, out: &mut [u8]) {
        if out.len() == 4
            && let Some(b) = self.blocks.iter().find(|b| b.ptr == addr)
        {
            return out.copy_from_slice(&b.lo.to_le_bytes());
        }
        for (a, part) in by_page(addr, out.len()) {
            let (written, initial, out) = (self.written.page(a), self.initial.page(a), &mut out[part]);
            // Nobody touched the page: what the loop below gives, without a look at each byte.
            if written.is_absent() && initial.is_absent() {
                self.unknown.set(true);
                out.fill(self.fill);
                continue;
            }
            for (i, b) in out.iter_mut().enumerate() {
                let a = a + i as u32;
                *b = written.get(a).or_else(|| initial.get(a)).unwrap_or_else(|| {
                    self.unknown.set(true);
                    self.fill
                });
            }
        }
    }

    fn wr_bytes(&mut self, _: u32, _: &[u8]) {
        unreachable!("a view is read only");
    }
}

/// The memory a struct is put back into. Only what differs becomes a write; a byte that the fixture does
/// not have and the original wrote always does, as what stands there is not known.
struct Back<'a> {
    initial: &'a ByteMap,
    written: &'a mut ByteMap,
    last: &'a ByteMap,
    blocks: &'a [Block],
    fill: u8,
}

impl Mem for Back<'_> {
    fn rd_bytes(&self, addr: u32, out: &mut [u8]) {
        let (initial, written, unknown) = (self.initial, &*self.written, &Cell::new(false));
        View { initial, written, blocks: self.blocks, fill: self.fill, unknown }.rd_bytes(addr, out);
    }

    fn wr_bytes(&mut self, addr: u32, data: &[u8]) {
        let mut changed = Vec::new();
        for (a, part) in by_page(addr, data.len()) {
            let (written, initial, last) = (self.written.page(a), self.initial.page(a), self.last.page(a));
            // Nobody touched the page and it has the filling still: every byte is `same` below.
            let absent = written.is_absent() && initial.is_absent() && last.is_absent();
            if absent && data[part.clone()].iter().all(|b| *b == self.fill) {
                continue;
            }
            for (i, &b) in data[part].iter().enumerate() {
                let a = a + i as u32;
                let same = match written.get(a).or_else(|| initial.get(a)) {
                    Some(was) => was == b,
                    None => b == self.fill && last.get(a).is_none(),
                };
                if !same {
                    changed.push((a, b));
                }
            }
        }
        changed.into_iter().for_each(|(a, b)| self.written.insert(a, b));
    }
}

/// What structs own during one fixture.
pub struct Moved {
    /// The structs before anything is read: it says which fields have moved.
    empty: State,
    /// Filled at the first use.
    state: OnceCell<State>,
    fill: u8,
    /// Guest memory holds the truth (`Ctx::with_memory`).
    in_memory: bool,
    blocks: Vec<Block>,
    /// The moved fields' places, in address order. Not those of blocks at [`UNKNOWN`].
    places: Vec<(u32, u32, &'static str)>,
    /// A byte that the original did not read went into this part.
    unknown: Cell<[bool; PARTS]>,
    /// A port used such a part before [`Moved::export`].
    used_unknown: bool,
    errors: RefCell<Vec<String>>,
}

impl Moved {
    pub fn new(empty: State, fill: u8, initial: &ByteMap, written: &ByteMap) -> Moved {
        let mut m = Moved {
            empty,
            state: OnceCell::new(),
            fill,
            in_memory: false,
            blocks: Vec::new(),
            places: Vec::new(),
            unknown: Cell::default(),
            used_unknown: false,
            errors: RefCell::default(),
        };
        m.find(initial, written);
        m
    }

    /// Finds the moved fields' heap blocks and places.
    fn find(&mut self, initial: &ByteMap, written: &ByteMap) {
        let before = std::mem::take(&mut self.blocks);
        let mut v = View { initial, written, blocks: &[], fill: self.fill, unknown: &Cell::new(false) };
        let mut blocks: Vec<Block> = Vec::new();
        let mut add = |v: &View, field, ptr, len| {
            let placed = || before.iter().find(|b| b.ptr == ptr && b.lo < UNKNOWN).map(|b| b.lo);
            let lo = v.known(ptr).or_else(placed).unwrap_or_else(|| {
                let end = blocks.iter().map(|b: &Block| b.hi).filter(|&hi| hi > UNKNOWN).max().unwrap_or(UNKNOWN);
                (end + 0xfff) & !0xfff
            });
            // A block whose size is only in its header is not found: its field is empty.
            if lo != 0 && len != 0 {
                blocks.push(Block { ptr, lo, hi: lo.saturating_add(len), field });
            }
            lo
        };
        for f in self.empty.fields().map(|(_, f)| f) {
            let len = f.stride * f.count;
            match f.place {
                Place::At(_) => {}
                Place::Block(ptr) => _ = add(&v, f, ptr, len),
                Place::Blocks { at, n } => (0..n).for_each(|i| _ = add(&v, f, at + i * 4, len)),
                Place::Rows { ptr, n } => {
                    let lo = add(&v, f, ptr, n * 4);
                    if lo != 0 {
                        (0..n).for_each(|i| _ = add(&v, f, lo + i * 4, len));
                    }
                }
                Place::Pictures(_) => panic!("`{}`: pictures are not found in a fixture yet", f.name),
            }
        }
        self.blocks = blocks;
        v.blocks = &self.blocks;
        let mut places = Vec::new();
        for f in self.empty.fields().map(|(_, f)| f) {
            let ranges = digest::data_ranges(&v, &|p| block_at(&self.blocks, p), f);
            places.extend(ranges.into_iter().filter(|r| r.0 < UNKNOWN).map(|(lo, hi)| (lo, hi, f.name)));
        }
        places.sort_unstable();
        self.places = places;
    }

    fn load(&self, initial: &ByteMap, written: &ByteMap) -> &State {
        assert!(!self.in_memory, "the state is in guest memory now (docs/BRIDGE.md)");
        self.state.get_or_init(|| {
            let mut s = self.empty.clone();
            let (unknown, mut parts) = (Cell::new(false), [false; PARTS]);
            let v = View { initial, written, blocks: &self.blocks, fill: self.fill, unknown: &unknown };
            s.import_each(&v, &|p| block_at(&self.blocks, p), |i| parts[i] = unknown.take());
            self.unknown.set(parts);
            s
        })
    }

    pub fn state(&self, initial: &ByteMap, written: &ByteMap) -> &State {
        self.load(initial, written)
    }

    pub fn state_mut(&mut self, initial: &ByteMap, written: &ByteMap) -> &mut State {
        self.load(initial, written);
        self.state.get_mut().expect("loaded")
    }

    /// Puts what the port changed into `written`; `last`: what the original wrote. False if guest memory
    /// holds the state already.
    pub fn export(&mut self, initial: &ByteMap, written: &mut ByteMap, last: &ByteMap) -> bool {
        if std::mem::replace(&mut self.in_memory, true) {
            return false;
        }
        self.used_unknown = self.used_unknown();
        if let Some(s) = self.state.take() {
            let mut back = Back { initial, written, last, blocks: &self.blocks, fill: self.fill };
            s.export(&mut back, &|p| block_at(&self.blocks, p), true);
        }
        true
    }

    /// The structs have the state again, from `written` and `initial` at the next use.
    pub fn import(&mut self, initial: &ByteMap, written: &ByteMap) {
        self.in_memory = false;
        self.find(initial, written);
    }

    /// `Backend::reference`. An address outside every known block goes to the first field of `into` whose
    /// block the fixture has no address for.
    pub fn reference(&mut self, p: u32, into: &[&'static str], initial: &ByteMap, written: &ByteMap) -> Ref {
        let r = self.find_field(p, into, initial, written);
        if r != Ref::Raw(p) || !(rl_mem::HEAP_BASE..UNKNOWN).contains(&p) || self.state.get().is_some() {
            return r;
        }
        let homeless = |b: &&mut Block| {
            b.lo >= UNKNOWN && into.contains(&b.field.name) && matches!(b.field.place, Place::Block(_))
        };
        let Some(b) = self.blocks.iter_mut().find(homeless) else { return r };
        (b.lo, b.hi) = (p, p + (b.hi - b.lo));
        self.places.push((b.lo, b.hi, b.field.name));
        self.places.sort_unstable();
        self.find_field(p, into, initial, written)
    }

    /// `Backend::find_field`.
    pub fn find_field(&self, p: u32, into: &[&'static str], initial: &ByteMap, written: &ByteMap) -> Ref {
        let v = View { initial, written, blocks: &self.blocks, fill: self.fill, unknown: &Cell::new(false) };
        reference(&v, &|p| block_at(&self.blocks, p), p, into)
    }

    /// `Backend::address`.
    pub fn address(&self, r: Ref, initial: &ByteMap, written: &ByteMap) -> u32 {
        let v = View { initial, written, blocks: &self.blocks, fill: self.fill, unknown: &Cell::new(false) };
        r.address(&v, &|p| block_at(&self.blocks, p))
    }

    /// `Backend::owned_bytes`.
    pub fn owned_bytes(&self, addr: u32, len: usize, initial: &ByteMap, written: &ByteMap) -> Vec<Option<u8>> {
        if self.in_memory || self.place_in(addr, len).is_none() {
            return Vec::new();
        }
        let v = View { initial, written, blocks: &self.blocks, fill: self.fill, unknown: &Cell::new(false) };
        self.load(initial, written).owned_bytes(&v, &|p| block_at(&self.blocks, p), addr, len)
    }

    /// The first moved field with a place in `[addr, addr + len)`.
    fn place_in(&self, addr: u32, len: usize) -> Option<&'static str> {
        let i = self.places.partition_point(|p| p.1 <= addr);
        self.places.get(i).filter(|p| (p.0 as u64) < addr as u64 + len as u64).map(|p| p.2)
    }

    /// Notes an access of `[addr, addr + len)` that touches the old place of a moved field while its struct
    /// has the truth.
    pub fn guard(&self, addr: u32, len: usize, what: &str) {
        if self.in_memory {
            return;
        }
        if let Some(name) = self.place_in(addr, len) {
            let e = format!("{what} the old place of `{name}`, which a struct owns now");
            let mut errors = self.errors.borrow_mut();
            if !errors.contains(&e) {
                errors.push(e);
            }
        }
    }

    /// The accesses [`Moved::guard`] noted.
    pub fn errors(&self) -> Vec<String> {
        self.errors.take()
    }

    /// Whether the port may have used a byte that the original did not read.
    pub fn used_unknown(&self) -> bool {
        let now = |s: &State| s.used().iter().zip(self.unknown.get()).any(|(used, unknown)| *used && unknown);
        self.used_unknown || self.state.get().is_some_and(now)
    }
}

fn block_at(blocks: &[Block], p: u32) -> Option<(u32, u32)> {
    blocks.iter().find(|b| b.lo == p).map(|b| (b.lo, b.hi))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The bytes one by one, as [`View`] and [`Back`] are meant: what the way by pages must give.
    fn slow_read(v: &View, addr: u32, out: &mut [u8]) {
        for (i, b) in out.iter_mut().enumerate() {
            *b = v.get(addr.wrapping_add(i as u32)).unwrap_or_else(|| {
                v.unknown.set(true);
                v.fill
            });
        }
    }

    fn slow_write(b: &mut Back, addr: u32, data: &[u8]) {
        for (i, &v) in data.iter().enumerate() {
            let a = addr.wrapping_add(i as u32);
            let same = match b.written.get(&a).or_else(|| b.initial.get(&a)) {
                Some(&was) => was == v,
                None => v == b.fill && b.last.get(&a).is_none(),
            };
            if !same {
                b.written.insert(a, v);
            }
        }
    }

    /// Reads and writes of 1 to 5 pages over maps that know all, some or none of each page.
    #[test]
    fn pages_give_what_single_bytes_give() {
        let mut seed = 0x1234_5678u32;
        let mut rand = |n: u32| {
            crate::rng::step(&mut seed);
            (seed >> 8) % n
        };
        for round in 0..400 {
            // Now and then across the end of the addresses.
            let base = if round % 8 == 0 { 0xffff_d000 } else { 0x1234_5000u32 };
            let maps: [ByteMap; 3] = std::array::from_fn(|_| {
                let mut m = ByteMap::new();
                for page in 0..6 {
                    let at = base.wrapping_add(page << 12);
                    match rand(4) {
                        0 => m.insert_run(at, &[rand(3) as u8 + 0xa4; 0x1000]),
                        1 => (0..20).for_each(|_| m.insert(at + rand(0x1000), rand(256) as u8)),
                        // A page that lost its bytes again.
                        2 => {
                            m.insert(at + 5, 1);
                            m.remove(&(at + 5));
                        }
                        _ => {}
                    }
                }
                m
            });
            let [initial, written, last] = &maps;
            let (addr, len, fill) = (base.wrapping_add(rand(0x1800)), 1 + rand(0x4000) as usize, FILLS[round % 2]);
            let read = |f: &dyn Fn(&View, &mut [u8])| {
                let (unknown, mut out) = (Cell::new(false), vec![0; len]);
                f(&View { initial, written, blocks: &[], fill, unknown: &unknown }, &mut out);
                (out, unknown.get())
            };
            let got = read(&|v, out| v.rd_bytes(addr, out));
            assert!(got == read(&|v, out| slow_read(v, addr, out)), "round {round}: read");
            // Written back as read, but for a few bytes, or none.
            let mut data = got.0;
            (0..rand(4)).for_each(|_| data[rand(len as u32) as usize] = rand(256) as u8);
            let write = |f: &dyn Fn(&mut Back, &[u8])| {
                let mut written = written.clone();
                f(&mut Back { initial, written: &mut written, last, blocks: &[], fill }, &data);
                written.keys().map(|a| (a, *written.get(&a).expect("a key"))).collect::<Vec<_>>()
            };
            assert!(
                write(&|b, d| b.wr_bytes(addr, d)) == write(&|b, d| slow_write(b, addr, d)),
                "round {round}: write"
            );
        }
    }
}
