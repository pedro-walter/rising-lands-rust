//! The unit table behind the bridge, against the original's memory: what is in the records, behind the table, behind an
//! array in a record, and at an address that is nobody's handle.

use super::*;
use crate::groups::{self, List};
use crate::layout::units::MemberList;
use crate::map::regions::SavedOccupant;
use crate::memory::free_locked;
use crate::port::testing::FlatBackend;
use crate::port::{FromReg, IntoReg};
use crate::sound::IndexPlace;
use rl_mem::Flat;

const LEN: u32 = Unit::COUNT * Unit::STRIDE;
/// How much of the memory on both sides of the table is compared too.
const AROUND: u32 = 0x1000;

/// A game and a plain memory with the same bytes in the table and around it, none of them alike for long; and where the
/// table is.
fn both() -> (FlatBackend, Flat, u32) {
    let (mut b, mut m) = (FlatBackend::default(), Flat::new());
    let bytes: Vec<u8> = (0..LEN + 2 * AROUND).map(|i| (i.wrapping_mul(0x9e37_79b1) >> 23) as u8).collect();
    let mut ctx = b.ctx();
    let table = UNITS_PTR.get(&ctx);
    UNITS_PTR.set(&mut m, table);
    m.wr_bytes(table - AROUND, &bytes);
    ctx.with_memory(|ctx| ctx.wr_bytes(table - AROUND, &bytes));
    (b, m, table)
}

fn same(ctx: &mut Ctx, m: &Flat, what: &str) {
    let lo = UNITS_PTR.get(m) - AROUND;
    let bytes = |m: &dyn Mem| {
        let mut v = vec![0; (LEN + 2 * AROUND) as usize];
        m.rd_bytes(lo, &mut v);
        v
    };
    let now = ctx.with_memory(|ctx| bytes(ctx));
    if let Some(i) = now.iter().zip(bytes(m)).position(|(a, b)| *a != b) {
        panic!("{what}: {:#x} differs", lo + i as u32);
    }
}

/// Reads and writes `field` of a unit through its handle and at the original's address of it, and compares.
macro_rules! field {
    ($ctx:ident, $m:ident, $u:ident, $get:ident, $set:ident, $t:ty $(, $i:expr)?) => {{
        let f = Unit::FIELDS.iter().find(|f| f.name == stringify!($get)).expect("a field");
        #[allow(unused_mut)]
        let mut at = $u.address(&$m).wrapping_add(f.off);
        $(at = at.wrapping_add(($i as u32).wrapping_mul(size_of::<$t>() as u32));)?
        let read = |m: &Flat| {
            let mut b = [0; size_of::<$t>()];
            m.rd_bytes(at, &mut b);
            <$t>::from_le_bytes(b)
        };
        let what = format!("{} of {:?} {:?}", stringify!($get), $u, ($($i,)?));
        assert_eq!($u.$get(&$ctx $(, $i)?), read(&$m), "{what}");
        let v = read(&$m).wrapping_mul(3).wrapping_add(0x55);
        $u.$set(&mut $ctx $(, $i)?, v);
        $m.wr_bytes(at, &v.to_le_bytes());
        assert_eq!($u.$get(&$ctx $(, $i)?), read(&$m), "{what}, written");
        what
    }};
}

#[test]
fn the_offsets_by_name() {
    let mut b = FlatBackend::default();
    let ctx = b.ctx();
    let u = Unit::at(7);
    assert_eq!(u.address(&ctx), UNITS_PTR.get(&ctx) + 7 * 0x114);
    let at = |name| u.address(&ctx) + Unit::FIELDS.iter().find(|f| f.name == name).expect("a field").off;
    assert_eq!((u.load_address(&ctx), u.sound_address(&ctx)), (at("load_len"), at("sound")));
    let saved = at("saved_occupants");
    assert_eq!([0, 3].map(|i| u.saved_occupant_address(&ctx, i)), [saved, saved + 6]);
    let f = Unit::FIELDS.iter().find(|f| f.name == "saved_occupants").expect("a field");
    assert_eq!(f.size, Unit::SAVED_OCCUPANTS_LEN * 2);
}

/// Numbers past the table, "none" (0xffff) among them, and the last units.
#[test]
fn a_unit_past_the_table_is_what_lies_behind_it() {
    let (mut b, mut m, _) = both();
    let mut ctx = b.ctx();
    for slot in [0, 1, 798, 799, 800, 801, 810, 0x3ff8 >> 3, 0xffff] {
        let u = Unit::at(slot);
        field!(ctx, m, u, owner, set_owner, u8);
        field!(ctx, m, u, kind, set_kind, u8);
        field!(ctx, m, u, state, set_state, u8);
        field!(ctx, m, u, tile, set_tile, u16);
        field!(ctx, m, u, load_len, set_load_len, u16);
        field!(ctx, m, u, dword_83, set_dword_83, u32);
        field!(ctx, m, u, steal_kind_low, set_steal_kind_low, u8);
        field!(ctx, m, u, sound, set_sound, u32);
        field!(ctx, m, u, saved_occupants, set_saved_occupants, u16, 3);
        let last = field!(ctx, m, u, attack_tick, set_attack_tick, u32);
        same(&mut ctx, &m, &last);
    }
}

/// An index past an array goes on in the record, then behind it: in the next one, behind the table. Also one that wraps
/// round to before the array.
#[test]
fn an_index_past_an_array_goes_on_behind_it() {
    let (mut b, mut m, _) = both();
    let mut ctx = b.ctx();
    for slot in [1, 798, 799] {
        let u = Unit::at(slot);
        for i in [30, 0x30, 0x80, 0x90, 0x500, u32::MAX] {
            field!(ctx, m, u, load_values, set_load_values, u16, i);
            field!(ctx, m, u, load_kinds, set_load_kinds, u8, i);
            field!(ctx, m, u, waypoints, set_waypoints, u16, i);
            field!(ctx, m, u, saved_occupants, set_saved_occupants, u16, i);
            let last = field!(ctx, m, u, countdowns, set_countdowns, u32, i);
            same(&mut ctx, &m, &last);
        }
        for at in [0, 0xbf, 0x113, 0x114, 0x200, 0xffff] {
            assert_eq!(u.byte(&ctx, at), m.rd8(u.address(&m) + at), "byte {at:#x} of {u:?}");
        }
    }
}

/// An address in a register that lies in the table but is no load, no sound's place and no saved occupant.
#[test]
fn an_address_that_is_no_handles_reads_the_structs() {
    let (mut b, mut m, table) = both();
    let mut ctx = b.ctx();
    for a in [table - 0x30, table, table + 0xb, table + 7 * 0x114 + 0x20, table + 799 * 0x114 + 0xc, table + LEN - 0x31]
    {
        let list = List::from_call(&ctx, a);
        assert_eq!(list, List::At(MemberList::from_addr(a)), "{a:#x}");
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

        let place = IndexPlace::from_call(&ctx, a);
        assert_eq!((place, place.get(&ctx)), (IndexPlace::At(a), m.rd32(a)));
        place.set(&mut ctx, 0x0102_0304);
        m.wr32(a, 0x0102_0304);
        same(&mut ctx, &m, &format!("the sound's place at {a:#x}"));
        assert_eq!(SavedOccupant::from_call(&ctx, a), SavedOccupant::At(a));
    }
    assert_eq!(
        [table - 4, table - 3, table + LEN - 1, table + LEN].map(|a| in_old_table(&ctx, a, 4)),
        [false, true, true, false]
    );
    for a in [table - 4, table - 3, table + LEN - 1, table + LEN] {
        assert_eq!(touches(&ctx, a, 4), in_old_table(&ctx, a, 4), "{a:#x}");
    }
    UNITS_PTR.set(&mut ctx, 0);
    assert!(!in_old_table(&ctx, 0, 4) && !touches(&ctx, 0, 4) && !touches(&ctx, table, 4), "no table");
}

/// A port that returns a unit's list returns its address, which leads to the unit again.
#[test]
fn a_units_list_goes_out_and_comes_back() {
    let mut b = FlatBackend::default();
    let ctx = b.ctx();
    for slot in [0, 5, 799] {
        let list = Unit::at(slot).load();
        let at = list.into_call(&ctx);
        assert_eq!(at, UNITS_PTR.get(&ctx) + slot * 0x114 + 0xa);
        assert_eq!(List::from_call(&ctx, at), list);
    }
}

/// The next user of the block finds the units in it, as the original leaves them, and what it does there is its own.
#[test]
fn a_freed_table_is_left_in_its_block() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    let table = UNITS_PTR.get(&ctx);
    Unit::at(3).set_tile(&mut ctx, 0x1234);
    // As `free_tables`, without the other tables.
    ctx.with_memory(|ctx| free_locked(ctx, table));
    ctx.state_mut().units.own_mut().freed = true;
    // The heap gives a freed block away much later: here at once.
    ctx.host().heap.sizes.insert(table, LEN);
    assert_eq!(UNITS_PTR.get(&ctx), table);
    assert_eq!(ctx.rd16(table + 3 * 0x114 + 8), 0x1234);
    ctx.wr16(table + 3 * 0x114 + 8, 0x4321);
    ctx.with_memory(|_| ());
    assert_eq!(ctx.rd16(table + 3 * 0x114 + 8), 0x4321, "nobody's but the block's");
}

#[test]
#[should_panic(expected = "the old place of the units")]
fn a_port_that_reads_a_unit_in_memory_stops_a_test() {
    let mut b = FlatBackend::default();
    let ctx = b.ctx();
    ctx.rd8(Unit::at(799).address(&ctx) + 0x113);
}
