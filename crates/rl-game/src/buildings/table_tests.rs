//! The building table and the clans' lists behind the bridge, against the original's memory: what is in the records,
//! behind the table, behind an array in a record, and at an address that is nobody's handle.

use crate::buildings;
use crate::groups::{self, List};
use crate::layout::buildings::{Building, ClanList, in_old_tables};
use crate::layout::economy::Storage;
use crate::layout::players::{LIST_OWNER, Thefts};
use crate::port::testing::FlatBackend;
use crate::port::{Ctx, FromReg, Mem};
use crate::sound::IndexPlace;
use rl_mem::Flat;

/// From the building counts to behind the last moved table that a building's number or a list reaches here.
const LO: u32 = 0x49a070;
const HI: u32 = 0x508200;

/// A game and a plain memory with the same bytes from [`LO`] to [`HI`], none of them alike for long.
fn both() -> (FlatBackend, Flat) {
    let (mut b, mut m) = (FlatBackend::default(), Flat::new());
    let bytes: Vec<u8> = (0..HI - LO).map(|i| (i.wrapping_mul(0x9e37_79b1) >> 23) as u8).collect();
    m.wr_bytes(LO, &bytes);
    // The pointers to the players' blocks: none.
    m.wr_bytes(0x5080a8, &[0; 8]);
    let mut ctx = b.ctx();
    ctx.with_memory(|ctx| {
        ctx.wr_bytes(LO, &bytes);
        ctx.wr_bytes(0x5080a8, &[0; 8]);
    });
    (b, m)
}

fn bytes(m: &impl Mem) -> Vec<u8> {
    let mut v = vec![0; (HI - LO) as usize];
    m.rd_bytes(LO, &mut v);
    v
}

fn same(ctx: &mut Ctx, m: &Flat, what: &str) {
    let now = ctx.with_memory(|ctx| bytes(ctx));
    if let Some(i) = now.iter().zip(bytes(m)).position(|(a, b)| *a != b) {
        panic!("{what}: {:#x} differs", LO + i as u32);
    }
}

/// Reads and writes `field` of a record through its handle and at the original's address of it, and compares.
macro_rules! field {
    ($ctx:ident, $m:ident, $r:ident, $handle:ident, $get:ident, $set:ident, $t:ty $(, $i:expr)?) => {{
        let f = $handle::FIELDS.iter().find(|f| f.name == stringify!($get)).expect("a field");
        #[allow(unused_mut)]
        let mut at = $r.address().wrapping_add(f.off);
        $(at = at.wrapping_add(($i as u32).wrapping_mul(size_of::<$t>() as u32));)?
        let read = |m: &Flat| {
            let mut b = [0; size_of::<$t>()];
            m.rd_bytes(at, &mut b);
            <$t>::from_le_bytes(b)
        };
        let what = format!("{} of {:?} {:?}", stringify!($get), $r, ($($i,)?));
        assert_eq!($r.$get(&$ctx $(, $i)?), read(&$m), "{what}");
        let v = read(&$m).wrapping_mul(3).wrapping_add(0x55);
        $r.$set(&mut $ctx $(, $i)?, v);
        $m.wr_bytes(at, &v.to_le_bytes());
        assert_eq!($r.$get(&$ctx $(, $i)?), read(&$m), "{what}, written");
        what
    }};
}

#[test]
fn the_offsets_by_name() {
    let b = Building::at(7);
    let at = |name| b.address() + Building::FIELDS.iter().find(|f| f.name == name).expect("a field").off;
    assert_eq!((b.members_address(), b.sound_address()), (at("members_len"), at("sound")));
    assert_eq!((b.slot_address(0), b.slot_address(3)), (at("slots"), at("slots") + 6));
    assert_eq!(Building::with_members_at(at("members_len")), Some(b));
    assert_eq!(Building::with_sound_at(at("sound")), Some(b));
    assert_eq!([0, 62, 64].map(|i| Building::with_slot_at(at("slots") + i)), [Some((b, 0)), Some((b, 31)), None]);
    assert_eq!(Building::at(1000).address(), ClanList::BASE, "the lists lie behind the buildings");
}

/// Numbers past the table: the clans' lists, the storage, the thefts, the local clan and hostile acts, the image's data
/// and the zero pages; and the last buildings.
#[test]
fn a_building_past_the_table_is_what_the_original_has_there() {
    let (mut b, mut m) = both();
    let mut ctx = b.ctx();
    for id in [0, 998, 999, 1000, 1001, 1016, 1033, 1034, 1040, 1061, 1631, 1632, 0x81c, 0x92b, 0x3e0a, 0xffff] {
        let r = Building::at(id);
        let mut last = String::new();
        field!(ctx, m, r, Building, owner, set_owner, u8);
        field!(ctx, m, r, Building, state, set_state, u8);
        field!(ctx, m, r, Building, kind, set_kind, u8);
        field!(ctx, m, r, Building, tile, set_tile, u16);
        field!(ctx, m, r, Building, members_len, set_members_len, u16);
        field!(ctx, m, r, Building, training_active, set_training_active, u8);
        field!(ctx, m, r, Building, training_progress, set_training_progress, u32);
        field!(ctx, m, r, Building, field_104, set_field_104, u8);
        field!(ctx, m, r, Building, sound, set_sound, u32);
        for i in [0, 29, 30, 200] {
            field!(ctx, m, r, Building, members_values, set_members_values, u16, i);
            last = field!(ctx, m, r, Building, members_kinds, set_members_kinds, u8, i);
        }
        same(&mut ctx, &m, &last);
    }
}

/// An index past the 30 members, the 32 slots and the 4 clans of a watch goes on in the record, then behind it: in the
/// next one, in the lists, in memory. Also one that wraps round to before the array.
#[test]
fn an_index_past_an_array_goes_on_behind_it() {
    let (mut b, mut m) = both();
    let mut ctx = b.ctx();
    for id in [0, 5, 998, 999] {
        let r = Building::at(id);
        for i in [31, 0x30, 0x80, 0x81, 0x82, 0x500, 0xffff, u32::MAX] {
            field!(ctx, m, r, Building, members_values, set_members_values, u16, i);
            field!(ctx, m, r, Building, members_kinds, set_members_kinds, u8, i);
            field!(ctx, m, r, Building, slots, set_slots, u16, i);
            let last = field!(ctx, m, r, Building, watch, set_watch, u8, i);
            same(&mut ctx, &m, &last);
        }
    }
    for index in [0, 43, 87, 88, 5000] {
        let r = ClanList::at(index);
        for i in [0, 29, 30, 48, 49, 0xffff] {
            field!(ctx, m, r, ClanList, values, set_values, u16, i);
            field!(ctx, m, r, ClanList, value_bytes, set_value_bytes, u8, i);
            field!(ctx, m, r, ClanList, count, set_count, u16);
            let last = field!(ctx, m, r, ClanList, kinds, set_kinds, u8, i);
            same(&mut ctx, &m, &last);
        }
    }
}

/// The neighbours that have a struct of their own get what is written past the buildings.
#[test]
fn past_the_buildings_lie_other_structs() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    let past = |addr: u32| {
        let off = addr - Building::BASE;
        (Building::at(off / Building::STRIDE).members(), off % Building::STRIDE)
    };
    // As the low bytes of a member list's words and kinds: any even offset is a word of it.
    let set = |ctx: &mut Ctx, addr: u32, v: u16| {
        let (l, off) = past(addr);
        l.set_values(ctx, off.wrapping_sub(0x12) / 2, v);
    };
    set(&mut ctx, ClanList::of(2, 7).address(), 0x1234);
    assert_eq!(ClanList::of(2, 7).len(&ctx), 0x1234);
    set(&mut ctx, Storage::BASE + 6, 0x2345);
    assert_eq!(ctx.with_memory(|ctx| ctx.rd16(Storage::BASE + 6)), 0x2345);
    set(&mut ctx, Thefts::BASE + 2, 0x0403);
    assert_eq!((Thefts::at(2).left(&ctx), Thefts::at(3).left(&ctx)), (3, 4));
    set(&mut ctx, 0x508040, 0x0201);
    assert_eq!(LIST_OWNER.get(&ctx), 2);
}

/// An address in a register that lies in the tables but is no list, no sound's place and no saved occupant.
#[test]
fn an_address_that_is_no_handles_reads_the_structs() {
    let (mut b, mut m) = both();
    let mut ctx = b.ctx();
    let end = ClanList::at(ClanList::COUNT).address();
    let odd = [
        Building::BASE - 0x30,
        Building::at(3).members_address() + 1,
        Building::at(999).members_address() + 0x20,
        Building::at(1000).members_address(),
        Building::at(1033).members_address(),
        ClanList::at(5).address() + 2,
        end - 0x31,
    ];
    for a in odd {
        let list = List::from_reg(a);
        assert!(matches!(list, List::At(_)), "{a:#x}");
        assert_eq!((list.len(&ctx), list.count(&ctx)), (m.rd16(a), m.rd16(a + 0x66)), "{a:#x}");
        assert_eq!((list.values(&ctx, 3), list.kinds(&ctx, 9)), (m.rd16(a + 0xc), m.rd8(a + 0x4b)), "{a:#x}");
        assert_eq!(list.value_low(&ctx, 29), m.rd8(a + 0x40), "{a:#x}");
        list.set_len(&mut ctx, 2);
        list.set_count(&mut ctx, 5);
        groups::add(&mut ctx, list, 6, 0x789a);
        m.wr16(a, 3);
        m.wr16(a + 0x66, 6);
        m.wr16(a + 0xa, 0x789a);
        m.wr8(a + 0x44, 6);
        same(&mut ctx, &m, &format!("the list at {a:#x}"));

        let place = IndexPlace::from_reg(a);
        assert_eq!((place, place.get(&ctx)), (IndexPlace::At(a), m.rd32(a)));
        place.set(&mut ctx, 0x0102_0304);
        m.wr32(a, 0x0102_0304);
        same(&mut ctx, &m, &format!("the sound's place at {a:#x}"));
    }
    assert_eq!(
        [Building::BASE - 5, Building::BASE - 3, end - 1, end].map(|a| in_old_tables(a, 4)),
        [false, true, true, false]
    );
}

/// The host's file calls get a record's bytes, whatever its number and the size that the file gives.
#[test]
fn records_without_a_place_in_the_table_are_in_memory() {
    let (mut b, m) = both();
    let mut ctx = b.ctx();
    for id in [0, 999, 1000, 1033, 1631] {
        let at = Building::at(id).address();
        let was = ctx.with_memory(|ctx| [ctx.rd32(at), ctx.rd32(at + 0x110), ctx.rd32(at + 0x114)]);
        assert_eq!(was, [m.rd32(at), m.rd32(at + 0x110), m.rd32(at + 0x114)]);
    }
}

/// A type's byte table is read with a 16 bit index: one below 0 is among the buildings (`sites::scan` has them).
#[test]
fn a_types_bytes_before_its_table_are_buildings() {
    let (mut b, m) = both();
    let mut ctx = b.ctx();
    for (index, at) in [(0xfffe, 0x4a5cf6), (0xffff, 0x4a5cf7), (0x8000, 0x49dcf8), (0x43d0, 0x49a0c8)] {
        assert_eq!(buildings::sequence_byte_reg(&mut ctx, 8, index), (index & 0xff00) | m.rd8(at) as u32, "{index:#x}");
    }
}

/// The counts of a clan have room for 22 types: the last clan's go on in the first building.
#[test]
fn the_last_clans_counts_go_on_in_the_first_building() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    for id in [6, 7] {
        let r = Building::at(id);
        r.set_state(&mut ctx, 1);
        r.set_owner(&mut ctx, 3);
        r.set_kind(&mut ctx, 22 + 0x40);
    }
    buildings::refresh_counts(&mut ctx);
    assert_eq!(ctx.with_memory(|ctx| ctx.rd8(Building::BASE + 0x40)), 2);
}
