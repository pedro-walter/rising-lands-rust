//! Synthetic memory: every field filled with bytes that depend on its name and offset only.

use super::table::FIELDS;
use super::*;
use crate::layout::research::ResearchState;
use crate::layout::sound::Channel;
use rl_mem::Flat;
use std::collections::HashSet;

/// The writable sections of the exe.
const IMAGE: [(u32, u32); 4] = [(0x494000, 0x499800), (0x49a000, 0x522400), (0x523000, 0x523e00), (0x52d000, 0x52d600)];

struct World {
    mem: Flat,
    blocks: Vec<(u32, u32)>,
    next: u32,
}

impl World {
    /// Every table allocated, the first block at `base`, in the table's order or backwards.
    fn new(base: u32, backwards: bool) -> World {
        let mut w = World { mem: Flat::new(), blocks: Vec::new(), next: base };
        let mut order: Vec<&Field> = FIELDS.iter().collect();
        if backwards {
            order.reverse();
        }
        for f in order {
            // The tables of the tiles are cut short: only the speed of the test needs it.
            let size = (f.stride * f.count).clamp(16, 0x2000);
            match f.place {
                Place::At(_) => {}
                Place::Block(p) => w.alloc(p, size),
                Place::Blocks { at, n } => (0..n).for_each(|i| w.alloc(at + i * 4, size)),
                Place::Rows { ptr, n } => {
                    w.alloc(ptr, n * 4);
                    let table = w.mem.rd32(ptr);
                    (0..n).for_each(|i| w.alloc(table + i * 4, size));
                }
                Place::Pictures(ptr) => {
                    w.alloc(ptr, 8);
                    let head = w.mem.rd32(ptr);
                    w.mem.wr16(head, 3);
                    w.alloc(head + 4, 12);
                    let table = w.mem.rd32(head + 4);
                    // The third picture is missing.
                    for i in 0..2 {
                        w.alloc(table + i * 4, 12);
                        let rec = w.mem.rd32(table + i * 4);
                        w.alloc(rec + 8, 32);
                    }
                }
            }
        }
        w.blocks.sort_unstable();
        let mut writes = Vec::new();
        for f in FIELDS {
            let mut at = 0;
            for p in w.memory().pieces(f) {
                let Piece::Data(lo, hi) = p else { continue };
                let seed = stand_in(f.name, 0);
                writes
                    .push((lo, (0..hi - lo).map(|i| (seed ^ (at + i).wrapping_mul(0x9e37)) as u8).collect::<Vec<_>>()));
                at += hi - lo;
            }
        }
        for (lo, b) in writes {
            w.mem.wr_bytes(lo, &b);
        }
        // Every address in the state: none, but for one of each kind in the sound channels.
        for f in FIELDS {
            let Place::At(lo) = f.place else {
                let Place::Block(p) = f.place else { continue };
                let lo = w.mem.rd32(p);
                f.refs.iter().for_each(|r| w.mem.wr32(lo + r, 0));
                continue;
            };
            (0..f.count).for_each(|i| f.refs.iter().for_each(|r| w.mem.wr32(lo + i * f.stride + r, 0)));
        }
        let units = w.mem.rd32(crate::layout::units::UNITS_PTR.addr);
        let ch = Channel::at(3);
        ch.set_index_ptr(&mut w.mem, units + 2 * 0x114 + 0x104);
        ch.set_holder(&mut w.mem, 0x52211c + 8);
        ch.set_scale(&mut w.mem, u32::MAX);
        w
    }

    /// A block of `size` bytes; its address goes to `ptr`.
    fn alloc(&mut self, ptr: u32, size: u32) {
        let hi = self.next + ((size + 15) & !15);
        self.blocks.push((self.next, hi));
        self.mem.wr32(ptr, self.next);
        self.next = hi + 0x40;
    }

    fn memory(&self) -> Memory<'_, Flat> {
        Memory::new(&self.mem, &self.blocks)
    }
}

/// What a field claims in the image, with no heap: its bytes, or the pointers to its blocks.
fn image_claims() -> Vec<(u32, u32, &'static str)> {
    let mem = Flat::new();
    let m = Memory::new(&mem, &[]);
    let mut v: Vec<_> = FIELDS.iter().flat_map(|f| m.claims(f).into_iter().map(|(a, b)| (a, b, f.name))).collect();
    v.sort_unstable();
    v
}

#[test]
fn no_two_fields_claim_a_byte() {
    for w in image_claims().windows(2) {
        assert!(w[0].1 <= w[1].0, "{} {:#x}..{:#x} runs into {} {:#x}", w[0].2, w[0].0, w[0].1, w[1].2, w[1].0);
    }
}

#[test]
fn fields_lie_in_the_writable_sections_and_have_their_own_names() {
    for (lo, hi, name) in image_claims() {
        assert!(IMAGE.iter().any(|s| s.0 <= lo && hi <= s.1), "{name}");
    }
    let names: HashSet<_> = FIELDS.iter().map(|f| f.name).collect();
    let stand_ins: HashSet<_> = FIELDS.iter().map(|f| stand_in(f.name, 0)).collect();
    assert_eq!((names.len(), stand_ins.len()), (FIELDS.len(), FIELDS.len()));
    for f in FIELDS {
        assert!(f.name.starts_with(&format!("{}.", f.owner.name())), "{}", f.name);
        assert!(f.refs.iter().all(|r| r + 4 <= f.stride), "{}", f.name);
        assert!(f.parts.iter().all(|p| p.off + p.size <= f.stride), "{}", f.name);
        assert_eq!(Field::named(f.name).unwrap().name, f.name);
    }
    assert!(Owner::ALL.iter().enumerate().all(|(i, o)| *o as usize == i), "digests are indexed by owner");
    assert!(Owner::Waves.is_subsystem() && !Owner::Session.is_subsystem());
}

/// Holes between the known tables, all of them 0 in every scenario (`batches/P6-13.md`). A field taken
/// out of the table, or cut short, shows here.
#[test]
fn the_rest_of_the_image_is_what_is_known_to_be_unused() {
    let mem = Flat::new();
    let rest = Memory::new(&mem, &[]).rest(&IMAGE);
    let total: u32 = rest.iter().map(|r| r.1 - r.0).sum();
    assert_eq!((rest.len(), total), (37, 9596), "{rest:x?}");
}

#[test]
fn a_digest_does_not_depend_on_where_the_blocks_are() {
    let (a, b) = (World::new(0x1000_0000, false), World::new(0x1012_3450, true));
    assert_ne!(a.blocks, b.blocks);
    assert_eq!(digests(&a.memory()), digests(&b.memory()));
    // The pointers are resolved: to the unit's sound index, to the second pair, and -1 as it is.
    let f = Field::named("sound.channels").unwrap();
    let mut c = Vec::new();
    a.memory().canon(f, &mut c);
    let ch = 3 * Channel::STRIDE as usize;
    assert_eq!(dword(&c, ch + 0x28), stand_in("units.records", 2 * 0x114 + 0x104));
    assert_eq!(dword(&c, ch + 0x20), stand_in("sound.pairs", 8));
    assert_eq!(dword(&c, ch + 0x1c), u32::MAX);
}

#[test]
fn a_byte_changed_in_any_field_changes_that_field_and_its_owner_only() {
    let mut w = World::new(0x1000_0000, false);
    let before = digests(&w.memory());
    let mut seen = HashSet::new();
    for f in FIELDS {
        let was = field_digest(&w.memory(), f);
        let data: Vec<(u32, u32)> = w
            .memory()
            .pieces(f)
            .iter()
            .filter_map(|p| if let Piece::Data(a, b) = p { Some((*a, *b)) } else { None })
            .collect();
        for at in [data[0].0, data[data.len() - 1].1 - 1] {
            let old = w.mem.rd8(at);
            w.mem.wr8(at, old ^ 0x10);
            assert_ne!(field_digest(&w.memory(), f), was, "{} at {at:#x}", f.name);
            if seen.insert(f.owner) {
                let now = digests(&w.memory());
                let differ: Vec<Owner> =
                    Owner::ALL.into_iter().filter(|o| now[*o as usize] != before[*o as usize]).collect();
                assert_eq!(differ, [f.owner], "{}", f.name);
                assert_eq!(owner_digest(&w.memory(), f.owner), now[f.owner as usize]);
            }
            w.mem.wr8(at, old);
        }
    }
    assert_eq!(seen.len(), Owner::ALL.len(), "every owner has fields");
    assert_eq!(digests(&w.memory()), before);
}

/// State kept in ordinary structs, as part C will have it.
struct Owned {
    seed: u32,
    research: [Research; 4],
    channels: Vec<OwnedChannel>,
}

struct Research {
    level: [u8; 4],
    area: u8,
    /// The three bytes the original never names.
    pad: [u8; 3],
    progress: f64,
}

/// Where a channel keeps its index: owned state has no address for it.
enum IndexAt {
    Nowhere,
    Unit(u32),
}

struct OwnedChannel {
    /// The dwords that are no address.
    words: [u32; 11],
    pair: Option<u32>,
    scale: u32,
    index: IndexAt,
}

impl Source for Owned {
    fn canon(&self, f: &Field, out: &mut Vec<u8>) -> bool {
        match f.name {
            "rng.seed" => out.extend(self.seed.to_le_bytes()),
            "research.states" => {
                for r in &self.research {
                    out.extend(r.level);
                    out.push(r.area);
                    out.extend(r.pad);
                    out.extend(r.progress.to_le_bytes());
                }
            }
            "sound.channels" => {
                for c in &self.channels {
                    let mut w = c.words;
                    w[8] = c.pair.map_or(0, |i| stand_in("sound.pairs", i * 8));
                    w[7] = c.scale;
                    w[10] = match c.index {
                        IndexAt::Nowhere => 0,
                        IndexAt::Unit(slot) => stand_in("units.records", slot * 0x114 + 0x104),
                    };
                    w.iter().for_each(|w| out.extend(w.to_le_bytes()));
                }
            }
            _ => return false,
        }
        true
    }
}

#[test]
fn an_owned_struct_gives_the_digest_of_the_original_bytes() {
    let w = World::new(0x1000_0000, false);
    let m = &w.mem;
    let mut own = Owned {
        seed: crate::layout::RNG_SEED.get(m),
        research: std::array::from_fn(|i| {
            let r = ResearchState::at(i as u32);
            Research {
                level: std::array::from_fn(|k| r.level(m, k as u32)),
                area: r.area(m),
                pad: std::array::from_fn(|k| m.rd8(r.addr + 5 + k as u32)),
                progress: r.progress(m),
            }
        }),
        channels: (0..Channel::COUNT)
            .map(|i| OwnedChannel {
                words: std::array::from_fn(|k| m.rd32(Channel::at(i).addr + k as u32 * 4)),
                pair: (i == 3).then_some(1),
                scale: if i == 3 { u32::MAX } else { 0 },
                index: if i == 3 { IndexAt::Unit(2) } else { IndexAt::Nowhere },
            })
            .collect(),
    };
    let mem = w.memory();
    assert_eq!(owner_digest(&own, Owner::Rng), owner_digest(&mem, Owner::Rng));
    // Part of the state moved, the rest still in memory: every digest is the same.
    assert_eq!(digests(&First(&[&own, &mem])), digests(&mem));
    // And a wrong value shows in its owner.
    own.channels[3].index = IndexAt::Unit(3);
    let now = digests(&First(&[&own, &mem]));
    let differ: Vec<_> = Owner::ALL.into_iter().filter(|o| now[*o as usize] != digests(&mem)[*o as usize]).collect();
    assert_eq!(differ, [Owner::Sound]);
}

#[test]
fn addresses_that_lead_nowhere_are_reported() {
    let mut w = World::new(0x1000_0000, false);
    let f = Field::named("shell.probe block").unwrap();
    let at = 0x4e2f34;
    // Freed memory: one stand-in for all of it.
    w.mem.wr32(at, 0x1fff_0000);
    let one = field_digest(&w.memory(), f);
    assert_eq!(w.memory().unresolved(f), [(0, 0x1fff_0000)]);
    w.mem.wr32(at, 0x1fff_0010);
    assert_eq!(field_digest(&w.memory(), f), one);
    // An address of code stays as it is.
    w.mem.wr32(at, 0x40_1234);
    assert!(w.memory().unresolved(f).is_empty());
    let mut b = Vec::new();
    w.memory().canon(f, &mut b);
    assert_eq!(dword(&b, 0), 0x40_1234);
    // The address of a block where the table lists none.
    let seed = Field::named("rng.seed").unwrap();
    assert!(w.memory().suspects(seed).is_empty());
    w.mem.wr32(0x497164, w.blocks[5].0);
    assert_eq!(w.memory().suspects(seed), [(0, w.blocks[5].0)]);
    assert!(w.memory().suspects(Field::named("graphics.sprites").unwrap()).is_empty());
}

#[test]
fn a_missing_block_is_empty_and_not_zero() {
    let mut w = World::new(0x1000_0000, false);
    let f = Field::named("projectiles.records").unwrap();
    let Place::Block(ptr) = f.place else { panic!() };
    let (lo, hi) = w.memory().block(w.mem.rd32(ptr)).unwrap();
    w.mem.wr_bytes(lo, &vec![0; (hi - lo) as usize]);
    let zero = field_digest(&w.memory(), f);
    // Freed, the pointer left behind (as the game does): the same as a null pointer.
    w.blocks.retain(|b| b.0 != lo);
    let freed = field_digest(&w.memory(), f);
    w.mem.wr32(ptr, 0);
    assert_eq!(field_digest(&w.memory(), f), freed);
    assert_ne!(freed, zero);
    assert_eq!(freed, hash(&[]));
}

#[test]
fn the_rest_is_what_no_field_claims() {
    let mut w = World::new(0x1000_0000, false);
    let mut ranges = IMAGE.to_vec();
    ranges.extend(&w.blocks);
    let before: u32 = w.memory().rest(&ranges).iter().map(|r| r.1 - r.0).sum();
    // A block nobody points to, and the end of the last section moved out by 8.
    let lost = (w.next, w.next + 0x20);
    w.blocks.push(lost);
    ranges.push(lost);
    ranges[3].1 += 8;
    let rest = w.memory().rest(&ranges);
    assert!(rest.contains(&lost) && rest.contains(&(0x52d600, 0x52d608)));
    assert_eq!(rest.iter().map(|r| r.1 - r.0).sum::<u32>(), before + 0x28);
}

#[test]
fn a_place_in_a_field_is_named() {
    let at = |f: &str, at: u32| Field::named(f).unwrap().locate(at);
    assert_eq!(at("units.records", 5 * 0x114 + 2), "record 5 state +0x2");
    assert_eq!(at("units.records", 5 * 0x114 + 1 + 0x108), "record 5 squad_next +0x109");
    assert_eq!(at("buildings.records", 0x1), "record 0 +0x1");
    assert_eq!(at("rng.seed", 3), "+0x3");
    assert_eq!(at("graphics.sprites", 0x30), "+0x30");
    assert_eq!(at("sound.music", 0x10), "volume +0x10");
}

#[test]
fn the_hash_sees_every_byte_and_the_length() {
    let b: Vec<u8> = (0..100u32).map(|i| (i * 7 + 3) as u8).collect();
    let mut seen = HashSet::new();
    for n in 0..=100 {
        assert!(seen.insert(hash(&b[..n])), "length {n}");
        for i in 0..n {
            let mut c = b[..n].to_vec();
            c[i] ^= 0x80;
            assert_ne!(hash(&c), hash(&b[..n]), "byte {i} of {n}");
        }
    }
    assert_ne!(hash(&[0]), hash(&[0, 0]));
}
