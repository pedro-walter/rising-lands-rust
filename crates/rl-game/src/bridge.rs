//! The bridge between the state that ordinary structs own ([`State`]) and the places where the
//! original keeps it (P6-15, `docs/BRIDGE.md`).
//!
//! The checks (state hashes, recordings with raw addresses, fixtures), the saves and the network look
//! at the original's memory. A subsystem that has moved into a struct writes itself back there
//! (**export**) before any of them looks, and reads itself from there (**import**) after any of them
//! may have written. The original's memory of a moved field, its **shadow**, stays where it was.
//!
//! * One side holds the truth at any time: the struct while the game's code runs, the memory
//!   between [`Bridge::export`] and [`Bridge::import`]. Using the struct meanwhile panics.
//! * A moved subsystem is a [`Part`]. It names its fields of the digest's table
//!   ([`crate::digest::table`]), which says where they are, and reads and writes each at the
//!   original's offsets ([`Reader`], [`Writer`]). The same code gives its digest ([`Source`]).
//! * With [`Bridge::check`] on, what goes wrong stops the run and says where:
//!   * a byte that `export` or `import` leaves out, or that does not come back as it was;
//!   * a read or a write of the shadow while the struct holds the truth ([`Bridge::guard`]), by a port
//!     that still uses the old place or by a host function that forgot to export;
//!   * the shadow is filled with [`PATTERN`] meanwhile, so that an access that does not pass the
//!     guard gives a wrong value, or is seen at the next export.

use crate::buildings::table::{Buildings, ClanLists};
use crate::digest::{self, Field, Source, UNRESOLVED, stand_in};
use crate::economy::Economy;
use crate::players::{Local, Players};
use crate::projectiles::Projectiles;
use crate::rng::Rng;
use crate::savegame::extra::Extra;
use crate::units::table::Units;
use rl_mem::{HEAP_BASE, Mem};
use std::cell::Cell;
use std::ops::{Deref, DerefMut};

/// What the shadow holds under [`Bridge::check`] while the struct has the truth.
pub const PATTERN: u8 = 0xa5;

/// The state that has left guest memory. Ports reach it with `Ctx::state` and `Ctx::state_mut`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct State {
    pub rng: Owned<Rng>,
    pub projectiles: Owned<Projectiles>,
    pub economy: Owned<Economy>,
    pub players: Owned<Players>,
    pub local: Owned<Local>,
    pub buildings: Owned<Buildings>,
    pub clan_lists: Owned<ClanLists>,
    pub units: Owned<Units>,
    /// Not the original's, so no [`Part`]: what fix C42 draws with.
    pub mark_ground: crate::hud::MarkGround,
    /// Not the original's either: the tasks that fix C46 has reported and that still go round.
    pub stuck_tasks: Vec<u32>,
    /// Nor this: the skirmish that starts with the next tick ([`crate::skirmish::request`]).
    pub skirmish: Option<crate::skirmish::Setup>,
    /// Nor this: what is played on a map of the network game ([`crate::skirmish::Game`]).
    pub network_map: crate::skirmish::Game,
    /// Nor this: what the host's campaign screens ask for, done by the next tick of the one-player menu
    /// ([`crate::campaign_menu`]).
    pub campaign: Option<crate::campaign_menu::Start>,
    /// Nor this: what goes behind a saved game. Unlike the others here it is a part of the game: every peer of a network
    /// game has the same, a recording begins with it, and the hashes of the state look at it.
    pub extra: Extra,
    /// Nor this: the commands of a network game on their way ([`crate::multiplayer::ahead`]). Each peer has its own view of
    /// them, so no hash looks at them.
    pub ahead: crate::multiplayer::ahead::Ahead,
}

/// What of [`State`] has no place in the original's memory, for a recording of the game (P6-46). A mission or a
/// skirmish that is asked for has begun by then.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Apart {
    pub mark_ground: [Vec<u8>; 3],
    pub stuck_tasks: Vec<u32>,
    pub network_map: crate::skirmish::Game,
    pub extra: Extra,
}

impl State {
    pub fn apart(&self) -> Apart {
        // Every field by name: a new one has to be thought of here.
        let State {
            rng: _,
            projectiles: _,
            economy: _,
            players: _,
            local: _,
            buildings: _,
            clan_lists: _,
            units: _,
            mark_ground,
            stuck_tasks,
            skirmish: _,
            network_map,
            extra,
            campaign: _,
            ahead: _,
        } = self;
        Apart {
            mark_ground: mark_ground.0.clone(),
            stuck_tasks: stuck_tasks.clone(),
            network_map: *network_map,
            extra: extra.clone(),
        }
    }

    pub fn set_apart(&mut self, a: Apart) {
        self.mark_ground = crate::hud::MarkGround(a.mark_ground);
        self.stuck_tasks = a.stuck_tasks;
        self.network_map = a.network_map;
        self.extra = a.extra;
        (self.skirmish, self.campaign) = (None, None);
    }
}

/// How many parts there are.
pub const PARTS: usize = 8;

impl State {
    fn parts(&self) -> [&dyn Part; PARTS] {
        [
            &self.rng.part,
            &self.projectiles.part,
            &self.economy.part,
            &self.players.part,
            &self.local.part,
            &self.buildings.part,
            &self.clan_lists.part,
            &self.units.part,
        ]
    }

    fn parts_mut(&mut self) -> [&mut dyn Part; PARTS] {
        [
            &mut self.rng.part,
            &mut self.projectiles.part,
            &mut self.economy.part,
            &mut self.players.part,
            &mut self.local.part,
            &mut self.buildings.part,
            &mut self.clan_lists.part,
            &mut self.units.part,
        ]
    }

    fn use_marks(&self) -> [&Cell<bool>; PARTS] {
        [
            &self.rng.used,
            &self.projectiles.used,
            &self.economy.used,
            &self.players.used,
            &self.local.used,
            &self.buildings.used,
            &self.clan_lists.used,
            &self.units.used,
        ]
    }

    /// Which parts the ports have used ([`Owned`]).
    pub fn used(&self) -> [bool; PARTS] {
        self.use_marks().map(Cell::get)
    }

    /// What the moved fields have of the bytes `[addr, addr + len)`; empty if none of them is theirs. A look
    /// at a field by its old place, for an index past the end of a table before it ([`crate::port::Ctx`]).
    pub fn owned_bytes(&self, mem: &dyn Mem, block: BlockAt, addr: u32, len: usize) -> Vec<Option<u8>> {
        let mut out = Vec::new();
        for (part, used) in self.parts().into_iter().zip(self.use_marks()) {
            for f in part.fields().iter().map(|n| named(n)) {
                let (mut before, mut bytes) = (0, Vec::new());
                for (lo, hi) in digest::data_ranges(mem, block, f) {
                    for i in 0..len {
                        let Some(a) = addr.checked_add(i as u32).filter(|a| (lo..hi).contains(a)) else { continue };
                        if bytes.is_empty() {
                            used.set(true);
                            bytes.resize(part.size(f.name) as usize, 0);
                            part.write(f.name, &mut Writer { bytes: &mut bytes, seen: None, to: Some((mem, block)) });
                        }
                        out.resize(len, None);
                        out[i] = Some(bytes[(before + a - lo) as usize]);
                    }
                    before += hi - lo;
                }
            }
        }
        out
    }

    /// [`State::import`] under check, telling `done` after each part which it was.
    pub fn import_each(&mut self, mem: &dyn Mem, block: BlockAt, mut done: impl FnMut(usize)) {
        for (i, p) in self.parts_mut().into_iter().enumerate() {
            import(p, mem, block, true);
            done(i);
        }
    }

    /// Reads every part from the original's places. `block`: the live heap block that starts at an address;
    /// `check`: whether to stop at a byte that is left out or does not come back as it was.
    pub fn import(&mut self, mem: &dyn Mem, block: BlockAt, check: bool) {
        self.parts_mut().into_iter().for_each(|p| import(p, mem, block, check));
    }

    /// Writes every part to the original's places.
    pub fn export(&self, mem: &mut dyn Mem, block: BlockAt, check: bool) {
        self.parts().into_iter().for_each(|p| export(p, mem, block, check));
    }

    /// The moved fields, each with its part.
    pub(crate) fn fields(&self) -> impl Iterator<Item = (&dyn Part, &'static Field)> {
        self.parts().into_iter().flat_map(|p| p.fields().iter().map(move |n| (p, named(n))))
    }

    /// Sets bytes of a field, for tests that have the original's bytes and no accessor.
    #[cfg(test)]
    pub(crate) fn poke(&mut self, field: &str, set: impl IntoIterator<Item = (u32, u8)>) {
        let part = self.parts_mut().into_iter().find(|p| p.fields().contains(&field)).expect("a moved field");
        let mut bytes = vec![0; part.size(field) as usize];
        part.write(field, &mut Writer { bytes: &mut bytes, seen: None, to: None });
        set.into_iter().for_each(|(at, b)| bytes[at as usize] = b);
        part.read(field, &mut Reader { bytes: &bytes, seen: None, mem: &rl_mem::Flat::new(), block: &|_| None });
    }

    /// Where the moved fields are in memory, `[lo, hi)`, in address order.
    pub fn places(&self, mem: &dyn Mem, block: BlockAt) -> Vec<(u32, u32)> {
        let mut v: Vec<_> = self.fields().flat_map(|(_, f)| digest::data_ranges(mem, block, f)).collect();
        v.sort_unstable();
        v
    }
}

fn import(part: &mut dyn Part, mem: &dyn Mem, block: BlockAt, check: bool) {
    for f in part.fields().iter().map(|n| named(n)) {
        let was = read_field(mem, block, f);
        let mut seen = vec![false; if check { was.len() } else { 0 }];
        part.read(f.name, &mut Reader { bytes: &was, seen: check.then_some(&mut seen), mem, block });
        if !check {
            continue;
        }
        all_seen(&seen, f, "import");
        assert_eq!(part.size(f.name) as usize, was.len(), "bridge: the size of `{}`, and of its place", f.name);
        let mut now = vec![0; was.len()];
        part.write(f.name, &mut Writer { bytes: &mut now, seen: None, to: Some((mem, block)) });
        if let Some(i) = was.iter().zip(&now).position(|(a, b)| a != b) {
            let at = f.locate(i as u32);
            panic!("bridge: `{}` {at} is {:#x} in memory and {:#x} from its struct", f.name, was[i], now[i]);
        }
    }
}

fn export(part: &dyn Part, mem: &mut dyn Mem, block: BlockAt, check: bool) {
    for f in part.fields().iter().map(|n| named(n)) {
        let n = part.size(f.name) as usize;
        // No records: the block is not allocated, and what the pointer leads to is not the part's.
        if n == 0 {
            continue;
        }
        let (mut bytes, mut seen) = (vec![0; n], vec![false; if check { n } else { 0 }]);
        let to = Some((&*mem, block));
        part.write(f.name, &mut Writer { bytes: &mut bytes, seen: check.then_some(&mut seen), to });
        all_seen(&seen, f, "export");
        write_field(mem, block, f, &bytes);
    }
}

fn named(name: &str) -> &'static Field {
    Field::named(name).unwrap_or_else(|| panic!("`{name}` is not in the digest's table"))
}

/// The digests of the moved fields, without the memory.
impl Source for State {
    fn canon(&self, f: &Field, out: &mut Vec<u8>) -> bool {
        let Some((part, _)) = self.fields().find(|(_, g)| g.name == f.name) else { return false };
        let at = out.len();
        out.resize(at + part.size(f.name) as usize, 0);
        part.write(f.name, &mut Writer { bytes: &mut out[at..], seen: None, to: None });
        true
    }
}

/// A part in [`State`], and whether a port has used it. The difftest needs to know: a call whose fixture
/// lacks some bytes of a part is run twice, but only if it used that part.
#[derive(Clone, Debug, Default)]
pub struct Owned<T> {
    part: T,
    used: Cell<bool>,
}

impl<T> Owned<T> {
    /// The part, for what the original does not have: that is no use of its state.
    pub fn own_mut(&mut self) -> &mut T {
        &mut self.part
    }
}

impl<T> Deref for Owned<T> {
    type Target = T;
    fn deref(&self) -> &T {
        self.used.set(true);
        &self.part
    }
}

impl<T> DerefMut for Owned<T> {
    fn deref_mut(&mut self) -> &mut T {
        self.used.set(true);
        &mut self.part
    }
}

impl<T: PartialEq> PartialEq for Owned<T> {
    fn eq(&self, other: &Self) -> bool {
        self.part == other.part
    }
}

impl<T: Eq> Eq for Owned<T> {}

/// A subsystem that owns its state.
pub trait Part {
    /// The fields of the digest's table it owns.
    fn fields(&self) -> &'static [&'static str];
    /// The size of a field now, as the original keeps it; 0 while its heap block is not allocated.
    fn size(&self, field: &str) -> u32;
    /// Takes a field from the original's bytes (none: its heap block is not allocated).
    fn read(&mut self, field: &str, r: &mut Reader);
    /// Gives a field as the original's bytes, each of them: also those that no code uses.
    fn write(&self, field: &str, w: &mut Writer);
}

/// Finds the live heap block `[lo, hi)` that starts at an address.
pub type BlockAt<'a> = &'a dyn Fn(u32) -> Option<(u32, u32)>;

/// An address the original keeps in its state, as an owned struct has it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ref {
    /// Byte `at` of a field of the digest's table.
    In(&'static str, u32),
    /// Any other value: null, -1, an address of code or of a host object.
    Raw(u32),
}

impl Ref {
    /// The address, where the original keeps the field.
    pub fn address(self, mem: &dyn Mem, block: BlockAt) -> u32 {
        let (name, mut off) = match self {
            Ref::Raw(p) => return p,
            Ref::In(name, off) => (name, off),
        };
        for (lo, hi) in digest::data_ranges(mem, block, named(name)) {
            if off < hi - lo {
                return lo + off;
            }
            off -= hi - lo;
        }
        panic!("a reference past the end of `{name}`")
    }
}

/// A field's bytes, all its records one after the other.
pub struct Reader<'a> {
    bytes: &'a [u8],
    /// Under check: the bytes taken so far.
    seen: Option<&'a mut [bool]>,
    mem: &'a dyn Mem,
    block: BlockAt<'a>,
}

impl Reader<'_> {
    pub fn len(&self) -> u32 {
        self.bytes.len() as u32
    }

    /// The field's heap block is not allocated.
    pub fn is_empty(&self) -> bool {
        self.bytes.is_empty()
    }

    pub fn bytes<const N: usize>(&mut self, at: u32) -> [u8; N] {
        let at = at as usize;
        if let Some(s) = &mut self.seen {
            s[at..at + N].fill(true);
        }
        self.bytes[at..at + N].try_into().expect("N bytes")
    }

    pub fn u32(&mut self, at: u32) -> u32 {
        u32::from_le_bytes(self.bytes(at))
    }

    /// The address at `at`, which may point into one of the fields `into`.
    pub fn reference(&mut self, at: u32, into: &[&'static str]) -> Ref {
        let p = self.u32(at);
        reference(self.mem, self.block, p, into)
    }
}

/// The address `p`, which may point into one of the fields `into`.
pub fn reference(mem: &dyn Mem, block: BlockAt, p: u32, into: &[&'static str]) -> Ref {
    let hit = into.iter().find_map(|&name| {
        let mut before = 0;
        for (lo, hi) in digest::data_ranges(mem, block, named(name)) {
            if (lo..hi).contains(&p) {
                return Some(Ref::In(name, before + p - lo));
            }
            before += hi - lo;
        }
        None
    });
    hit.unwrap_or(Ref::Raw(p))
}

/// Where a field's bytes go: to its place in memory, or into its digest.
pub struct Writer<'a> {
    bytes: &'a mut [u8],
    /// Under check: the bytes given so far.
    seen: Option<&'a mut [bool]>,
    /// The memory the addresses are of; none: the canonical form ([`stand_in`]).
    to: Option<(&'a dyn Mem, BlockAt<'a>)>,
}

impl Writer<'_> {
    pub fn bytes(&mut self, at: u32, b: &[u8]) {
        let at = at as usize;
        if let Some(s) = &mut self.seen {
            s[at..at + b.len()].fill(true);
        }
        self.bytes[at..at + b.len()].copy_from_slice(b);
    }

    pub fn u32(&mut self, at: u32, v: u32) {
        self.bytes(at, &v.to_le_bytes());
    }

    pub fn reference(&mut self, at: u32, r: Ref) {
        let v = match (r, self.to) {
            (Ref::Raw(v), Some(_)) => v,
            (Ref::Raw(v), None) if v >= HEAP_BASE && v != u32::MAX => UNRESOLVED,
            (Ref::Raw(v), None) => v,
            (Ref::In(name, off), None) => stand_in(name, off),
            (Ref::In(..), Some((mem, block))) => r.address(mem, block),
        };
        self.u32(at, v);
    }
}

fn read_field(mem: &dyn Mem, block: BlockAt, f: &Field) -> Vec<u8> {
    let mut out = Vec::new();
    for (lo, hi) in digest::data_ranges(mem, block, f) {
        let at = out.len();
        out.resize(at + (hi - lo) as usize, 0);
        mem.rd_bytes(lo, &mut out[at..]);
    }
    out
}

fn write_field(mem: &mut dyn Mem, block: BlockAt, f: &Field, mut bytes: &[u8]) {
    for (lo, hi) in digest::data_ranges(mem, block, f) {
        let Some((now, rest)) = bytes.split_at_checked((hi - lo) as usize) else {
            panic!("bridge: `{}` is smaller than its place", f.name);
        };
        mem.wr_bytes(lo, now);
        bytes = rest;
    }
    assert!(bytes.is_empty(), "bridge: `{}` is larger than its place", f.name);
}

/// [`State`] beside its shadow, and which of them holds the truth.
#[derive(Default)]
pub struct Bridge {
    state: State,
    /// The struct holds the truth. Not so at first: the exe's data section is the initial state.
    owned: bool,
    /// Whether mistakes are looked for (the module's doc).
    pub check: bool,
    /// Under check, while the struct has the truth: the shadow, `[lo, hi)` and its field, in address order.
    guarded: Vec<(u32, u32, &'static Field)>,
}

impl Bridge {
    /// The bridge of a copy of a game's memory, with what of that a save needs and the memory has not got.
    pub fn for_a_save(&self) -> Bridge {
        let State { extra, network_map, .. } = &self.state;
        Bridge {
            state: State { extra: extra.clone(), network_map: *network_map, ..State::default() },
            ..Bridge::default()
        }
    }

    /// Whether the struct holds the truth.
    pub fn is_owned(&self) -> bool {
        self.owned
    }

    pub fn state(&self) -> &State {
        assert!(self.owned, "the state is in guest memory now (docs/BRIDGE.md)");
        &self.state
    }

    pub fn state_mut(&mut self) -> &mut State {
        assert!(self.owned, "the state is in guest memory now (docs/BRIDGE.md)");
        &mut self.state
    }

    /// [`State::extra`], which is here also while guest memory holds the truth: it has no place there.
    pub fn extra(&self) -> &Extra {
        &self.state.extra
    }

    pub fn extra_mut(&mut self) -> &mut Extra {
        &mut self.state.extra
    }

    /// [`State::ahead`], likewise.
    pub fn ahead(&self) -> &crate::multiplayer::ahead::Ahead {
        &self.state.ahead
    }

    pub fn ahead_mut(&mut self) -> &mut crate::multiplayer::ahead::Ahead {
        &mut self.state.ahead
    }

    /// [`State::places`].
    pub fn places(&self, mem: &dyn Mem, block: BlockAt) -> Vec<(u32, u32)> {
        self.state.places(mem, block)
    }

    /// Makes guest memory hold the truth. False if it did already.
    pub fn export(&mut self, mem: &mut dyn Mem, block: BlockAt) -> bool {
        if !std::mem::take(&mut self.owned) {
            return false;
        }
        if self.check {
            self.check_pattern(mem);
            self.guarded.clear();
        }
        self.state.export(mem, block, self.check);
        true
    }

    /// Makes the struct hold the truth. False if it did already.
    pub fn import(&mut self, mem: &mut dyn Mem, block: BlockAt) -> bool {
        if std::mem::replace(&mut self.owned, true) {
            return false;
        }
        self.state.import(mem, block, self.check);
        if self.check {
            self.guard_shadow(mem, block);
        }
        true
    }

    /// Panics if `[addr, addr + len)` touches the shadow while the struct holds the truth. Only under
    /// check; otherwise there is nothing to compare with.
    #[inline]
    pub fn guard(&self, addr: u32, len: usize, what: &str) {
        if !self.guarded.is_empty() {
            self.guard_hit(addr, len, what);
        }
    }

    #[cold]
    #[inline(never)]
    fn guard_hit(&self, addr: u32, len: usize, what: &str) {
        let end = addr as u64 + len as u64;
        let i = self.guarded.partition_point(|g| g.1 <= addr);
        if let Some((lo, _, f)) = self.guarded.get(i).filter(|g| (g.0 as u64) < end) {
            panic!(
                "bridge: {what} of {addr:#x} +{len:#x}, the old place of `{}` ({lo:#x}), which a struct owns now",
                f.name
            );
        }
    }

    fn guard_shadow(&mut self, mem: &mut dyn Mem, block: BlockAt) {
        self.guarded.clear();
        for (_, f) in self.state.fields() {
            self.guarded.extend(digest::data_ranges(mem, block, f).into_iter().map(|(lo, hi)| (lo, hi, f)));
        }
        self.guarded.sort_unstable_by_key(|g| g.0);
        for &(lo, hi, _) in &self.guarded {
            mem.wr_bytes(lo, &vec![PATTERN; (hi - lo) as usize]);
        }
    }

    /// The pattern is as [`Bridge::guard_shadow`] left it.
    fn check_pattern(&self, mem: &dyn Mem) {
        for &(lo, hi, f) in &self.guarded {
            let mut b = vec![0; (hi - lo) as usize];
            mem.rd_bytes(lo, &mut b);
            if let Some(i) = b.iter().position(|b| *b != PATTERN) {
                panic!(
                    "bridge: {:#x}, the old place of `{}`, was written: a struct owns it now",
                    lo + i as u32,
                    f.name
                );
            }
        }
    }
}

fn all_seen(seen: &[bool], f: &Field, what: &str) {
    if let Some(i) = seen.iter().position(|s| !s) {
        panic!("bridge: {what} leaves out `{}` {}", f.name, f.locate(i as u32));
    }
}

#[cfg(test)]
#[path = "bridge/tests.rs"]
mod tests;
