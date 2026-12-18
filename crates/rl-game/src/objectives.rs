//! The mission objectives check (P3-023). `docs/re/OBJECTIVES.md`; layout in
//! [`crate::layout::objectives`].

use crate::buildings;
use crate::buildings::area::occupied_centre;
use crate::campaign;
use crate::diplomacy::allied;
use crate::economy::stock::can_afford_reg;
use crate::layout::objectives::{OBJECTIVE_DONE, Objective, RIVALS_IN_ZONE, VICTORY_FLAG};
use crate::layout::units::{HUMAN_UNITS_ALIVE, OTHER_UNITS_ALIVE};
use crate::map::tiles::fog_revealed;
use crate::misc::util::{zone_at, zone_origin};
use crate::port::{Ctx, Mem, port};
use crate::research;
use crate::savefile;
use rl_mem::Array;

/// Per clan: a count the type 5 objective requires to be 0 for every rival clan (with
/// [`CLAN_COUNT_B`]); presumably units alive. Role *unverified*.
pub const CLAN_COUNT_A: Array<u16> = Array::new(0x4e1928, 4);
/// Per clan: the second count of the type 5 objective; presumably buildings. Role *unverified*.
pub const CLAN_COUNT_B: Array<u32> = Array::new(0x4dfaa8, 4);

/// Buildings slots scanned by the type 4 objective.
const BUILDINGS: u16 = 1000;

/// Sets the done flag of objective `i` to `done`, writing only when it changes (as the original).
fn set_done(ctx: &mut Ctx, i: u32, done: bool) {
    let was = OBJECTIVE_DONE.get(ctx, i) != 0;
    if was != done {
        OBJECTIVE_DONE.set(ctx, i, done as u8);
    }
}

/// Whether building `b` stands in one of the zones of objective `rec` (the record's address): a
/// zone id `0xff` matches any zone.
fn in_zone(ctx: &mut Ctx, rec: u32, b: u16) -> bool {
    let tile = occupied_centre(ctx, b) as u16;
    let zone = zone_at(ctx, tile) as u16;
    (0..3).any(|k| {
        let z = ctx.rd16(rec + 4 + 2 * k);
        z == 0xff || zone == z
    })
}

/// Guest `0x458606`: whether clan `clan` (AL) holds all the mission's objectives (in AL; the
/// rest of EAX is left from the last step). Updates each slot's done flag as described in
/// `docs/re/OBJECTIVES.md`: types 0-2 are stocks ([`can_afford_reg`]), 3 lab discoveries, 4 a
/// building of the type in a zone (each matching building sets or clears the flag, so the last
/// one decides), 5 no rival clan left; type `0xff` in slot 0 fails. Mission 6 replaces the
/// answer with whether the origin of zone 0 is revealed to the clan. A success sets
/// [`VICTORY_FLAG`]; with no human units left the answer is 1 and the flag is cleared. In missions
/// 8 and 0xd, on victory, [`RIVALS_IN_ZONE`] counts the other clans with a building of the type
/// of the last type 4 slot that held in one of its zones (the slot number is a stack local the
/// original sets only then; otherwise it is whatever the stack held).
#[port(0x458606, abi = "eax=clan:u8 -> eax", check = 0x4ab0_a2b6, clobbers = "eflags")]
pub fn check(ctx: &mut Ctx, clan: u8) -> u32 {
    // The original's frame (saved registers and locals) is kept clear of the callees' frames, so
    // that its uninitialised local at [esp+8] (the held slot) can be read where it is used.
    let slot_local = ctx.sp().wrapping_sub(0x24);
    ctx.with_stack(0x2c, |ctx, _| check_in_frame(ctx, clan, slot_local))
}

fn check_in_frame(ctx: &mut Ctx, clan: u8, slot_local: u32) -> u32 {
    let mut held_slot = None;
    let mut ok = true;
    for i in 0..10u32 {
        let o = Objective::at(i);
        let kind = o.kind(ctx);
        let value = if matches!(kind, 0..=3) { o.value(ctx) } else { 0 };
        match kind {
            0..=3 => {
                let held = match kind {
                    0 => can_afford_reg(ctx, value as u32, 0, 0, clan) as u8 != 0,
                    1 => can_afford_reg(ctx, 0, value, 0, clan) as u8 != 0,
                    2 => can_afford_reg(ctx, 0, 0, value, clan) as u8 != 0,
                    _ => research::discoveries(ctx, clan) as i32 >= value as i32,
                };
                ok &= held;
                set_done(ctx, i, held);
            }
            4 => {
                for b in 0..BUILDINGS {
                    if buildings::is_active(ctx, b) == 0
                        || buildings::owner(ctx, b).0 as u8 != clan
                        || buildings::kind(ctx, b) & 0xff != o.value(ctx) as u32
                    {
                        continue;
                    }
                    let hit = in_zone(ctx, o.addr, b);
                    if hit {
                        held_slot = Some(i);
                    }
                    set_done(ctx, i, hit);
                }
                if OBJECTIVE_DONE.get(ctx, i) == 0 {
                    ok = false;
                }
            }
            5 => {
                OBJECTIVE_DONE.set(ctx, i, 1);
                for c in 0..4u8 {
                    if c == clan || allied(ctx, clan, c) {
                        continue;
                    }
                    if CLAN_COUNT_A.get(ctx, c as u32) != 0 || CLAN_COUNT_B.get(ctx, c as u32) != 0 {
                        OBJECTIVE_DONE.set(ctx, i, 0);
                    }
                }
                ok &= OBJECTIVE_DONE.get(ctx, i) & 1 != 0;
            }
            0xff if i == 0 => {
                set_done(ctx, 0, false);
                ok = false;
            }
            _ => {}
        }
    }
    if campaign::mission(ctx).0 == 6 {
        let tile = zone_origin(ctx, 0);
        ok = fog_revealed(ctx, tile & 0xffff, clan) as u8 != 0;
    }
    if ok {
        VICTORY_FLAG.set(ctx, 1);
    }
    let alive = HUMAN_UNITS_ALIVE.get(ctx);
    if alive == 0 {
        ok = true;
        VICTORY_FLAG.set(ctx, 0);
    }
    let answer = |eax: u32| (eax & !0xff) | ok as u32;
    if !ok || VICTORY_FLAG.get(ctx) == 0 {
        return answer(alive as u32);
    }
    let m = campaign::mission(ctx).0;
    if m != 8 {
        let m = campaign::mission(ctx).0;
        if m != 0xd {
            return answer(m as u32);
        }
    }
    let slot = held_slot.unwrap_or_else(|| ctx.rd32(slot_local));
    count_rivals(ctx, clan, slot as u16);
    answer(4)
}

/// Sets [`RIVALS_IN_ZONE`] to the number of clans 0-3 other than `clan` (and not 200) with a
/// building of the type of objective `slot` in one of its zones.
fn count_rivals(ctx: &mut Ctx, clan: u8, slot: u16) {
    // Raw address: the slot may be stack garbage past the 10 records.
    let rec = Objective::at(0).addr.wrapping_add(slot as u32 * 10);
    // The flags are the bytes at [esp+4] of the original; an owner of 8 would land on its clan
    // byte ([esp+0xc]) and make it 1.
    let mut clan = clan;
    let mut rivals = [false; 256];
    for b in 0..BUILDINGS {
        if buildings::is_active(ctx, b) == 0 {
            continue;
        }
        let owner = buildings::owner(ctx, b).0 as u8;
        if owner == clan || buildings::owner(ctx, b).0 as u8 == 0xc8 {
            continue;
        }
        let value = ctx.rd16(rec + 2) as u32;
        if buildings::kind(ctx, b) & 0xff != value || !in_zone(ctx, rec, b) {
            continue;
        }
        let owner = buildings::owner(ctx, b).0 as u8;
        rivals[owner as usize] = true;
        if owner == 8 {
            clan = 1;
        }
    }
    RIVALS_IN_ZONE.set(ctx, 0);
    for &r in &rivals[..4] {
        if r {
            RIVALS_IN_ZONE.set(ctx, RIVALS_IN_ZONE.get(ctx).wrapping_add(1));
        }
    }
}

/// Guest `0x458b05`: reads a mission's objectives from the open file: every slot is marked
/// unused, then come a word count and a word size, then `count` records of `size` bytes into
/// the slots (each slot's done flag cleared). The two words are read into the original's frame.
#[port(0x458b05, abi = "", check = 0x4955_13ab, clobbers = "eax, eflags")]
pub fn load_mission(ctx: &mut Ctx) {
    // 3 saved registers and 8 bytes of locals: the size at +0, the count at +4.
    ctx.with_stack(0x14, |ctx, esp| {
        for i in 0..10 {
            Objective::at(i).set_kind(ctx, 0xff);
        }
        savefile::read(ctx, esp + 4, 2);
        savefile::read(ctx, esp, 2);
        let mut i = 0u16;
        while i < ctx.rd16(esp + 4) {
            let size = ctx.rd16(esp) as u32;
            savefile::read(ctx, Objective::at(i as u32).addr, size);
            OBJECTIVE_DONE.set(ctx, i as u32, 0);
            i = i.wrapping_add(1);
        }
    });
}

/// Guest `0x458b72`: reads the objective state from the open save file: the slots, the
/// victory flag, the two unit counts and the done flags.
#[port(0x458b72, frame = 0x4, abi = "", check = 0x6312_e5b9, clobbers = "eax, eflags")]
pub fn load_state(ctx: &mut Ctx) {
    for (at, n) in STATE_BLOCKS {
        savefile::read(ctx, at, n);
    }
}

/// Guest `0x458bc0`: writes the objective state to the open save file ([`load_state`]).
#[port(0x458bc0, frame = 0x4, abi = "", check = 0x6312_e5b9, clobbers = "eax, eflags")]
pub fn save_state(ctx: &mut Ctx) {
    for (at, n) in STATE_BLOCKS {
        savefile::write(ctx, at, n);
    }
}

/// The blocks of [`load_state`] and [`save_state`], in file order.
const STATE_BLOCKS: [(u32, u32); 5] = [
    (Objective::BASE, 100),
    (VICTORY_FLAG.addr, 1),
    (OTHER_UNITS_ALIVE.addr, 2),
    (HUMAN_UNITS_ALIVE.addr, 2),
    (OBJECTIVE_DONE.at(0), 10),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::economy::stock;
    use crate::layout::CAMPAIGN_MISSION;
    use crate::layout::buildings::Building;
    use crate::port::testing::FlatBackend;

    fn slot(ctx: &mut Ctx, i: u32, kind: u8, value: u16, zones: [u16; 3]) {
        let o = Objective::at(i);
        o.set_kind(ctx, kind);
        o.set_value(ctx, value);
        for (k, z) in zones.into_iter().enumerate() {
            ctx.wr16(o.addr + 4 + 2 * k as u32, z);
        }
    }

    fn empty(ctx: &mut Ctx) {
        for i in 0..10 {
            slot(ctx, i, 8, 0, [0xff; 3]);
        }
        HUMAN_UNITS_ALIVE.set(ctx, 0x103);
        CAMPAIGN_MISSION.set(ctx, 1);
    }

    #[test]
    fn stock_objectives_set_and_clear_their_flags() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        empty(&mut ctx);
        slot(&mut ctx, 0, 0, 5, [0xff; 3]);
        slot(&mut ctx, 1, 1, 0, [0xff; 3]);
        assert_eq!(check(&mut ctx, 0) & 0xff, 0);
        assert_eq!((OBJECTIVE_DONE.get(&ctx, 0), OBJECTIVE_DONE.get(&ctx, 1)), (0, 1));
        stock::set(&mut ctx, crate::layout::economy::FOOD as u8, 9, 0);
        assert_eq!(check(&mut ctx, 0), 1);
        assert_eq!((OBJECTIVE_DONE.get(&ctx, 0), VICTORY_FLAG.get(&ctx)), (1, 1));
    }

    #[test]
    fn a_leading_unused_slot_fails_and_no_units_left_wins_without_victory() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        empty(&mut ctx);
        slot(&mut ctx, 0, 0xff, 0, [0xff; 3]);
        OBJECTIVE_DONE.set(&mut ctx, 0, 1);
        assert_eq!(check(&mut ctx, 0), 0x0100);
        assert_eq!(OBJECTIVE_DONE.get(&ctx, 0), 0);
        HUMAN_UNITS_ALIVE.set(&mut ctx, 0);
        assert_eq!(check(&mut ctx, 0), 1);
        assert_eq!(VICTORY_FLAG.get(&ctx), 0);
    }

    #[test]
    fn rivals_and_buildings_in_zones() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        empty(&mut ctx);
        // Type 5: clan 2 still has a count.
        slot(&mut ctx, 0, 5, 0, [0xff; 3]);
        CLAN_COUNT_A.set(&mut ctx, 2, 1);
        assert_eq!(check(&mut ctx, 0) & 0xff, 0);
        CLAN_COUNT_A.set(&mut ctx, 2, 0);
        // Type 4: a building of type 3 of clan 0, any zone; mission 8 counts clan 1's one.
        slot(&mut ctx, 1, 4, 3, [0xff; 3]);
        for (id, owner) in [(0u32, 0u8), (1, 1)] {
            let bd = Building::at(id);
            bd.set_kind(&mut ctx, 3);
            bd.set_state(&mut ctx, 4);
            bd.set_owner(&mut ctx, owner);
        }
        CAMPAIGN_MISSION.set(&mut ctx, 8);
        assert_eq!(check(&mut ctx, 0), 1);
        assert_eq!((OBJECTIVE_DONE.get(&ctx, 1), RIVALS_IN_ZONE.get(&ctx)), (1, 1));
        CAMPAIGN_MISSION.set(&mut ctx, 2);
        assert_eq!(check(&mut ctx, 0), 1);
        OBJECTIVE_DONE.set(&mut ctx, 1, 0);
        Building::at(0).set_owner(&mut ctx, 2);
        assert_eq!(check(&mut ctx, 0), 0x0100);
    }

    #[test]
    fn stone_and_research_objectives_use_the_stock_and_discoveries() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        empty(&mut ctx);
        slot(&mut ctx, 0, 2, 4, [0xff; 3]);
        slot(&mut ctx, 1, 3, 2, [0xff; 3]);
        stock::set(&mut ctx, crate::layout::economy::METAL_SCRAPS as u8, 4, 0);
        crate::layout::research::DISCOVERIES_THIS_MISSION.set(&mut ctx, 0, 3);
        assert_eq!(check(&mut ctx, 0), 1);
        crate::layout::research::DISCOVERIES_THIS_MISSION.set(&mut ctx, 0, 0);
        assert_eq!(check(&mut ctx, 0) & 0xff, 0);
        crate::layout::research::DISCOVERIES_THIS_MISSION.set(&mut ctx, 0, 2);
        stock::set(&mut ctx, crate::layout::economy::METAL_SCRAPS as u8, 3, 0);
        assert_eq!(check(&mut ctx, 0) & 0xff, 0);
        stock::set(&mut ctx, crate::layout::economy::METAL_SCRAPS as u8, 4, 0);
        assert_eq!(check(&mut ctx, 0), 1);
    }

    #[test]
    fn mission_six_needs_the_first_zone_revealed() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        empty(&mut ctx);
        CAMPAIGN_MISSION.set(&mut ctx, 6);
        crate::layout::map::FOG_MAPS.set(&mut ctx, 0, 0x00a0_0000);
        ctx.wr8(0x00a0_0000, 0x10);
        check(&mut ctx, 0);
        assert_eq!(VICTORY_FLAG.get(&ctx), 0);
        ctx.wr8(0x00a0_0000, 0);
        assert_eq!(check(&mut ctx, 0) & 0xff, 1);
        assert_eq!(VICTORY_FLAG.get(&ctx), 1);
    }

    #[test]
    fn mission_thirteen_counts_the_rivals_in_zone() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        empty(&mut ctx);
        CAMPAIGN_MISSION.set(&mut ctx, 0xd);
        slot(&mut ctx, 0, 4, 4, [0xff; 3]);
        // Buildings of clan 0, a rival, the neutral clan and an owner that hits the byte quirk.
        for (id, owner) in [(0u32, 0u8), (1, 1), (2, 0xc8), (3, 8)] {
            let bd = Building::at(id);
            bd.set_kind(&mut ctx, 4);
            bd.set_state(&mut ctx, 4);
            bd.set_owner(&mut ctx, owner);
        }
        assert_eq!(check(&mut ctx, 0) & 0xff, 1);
        assert_eq!(VICTORY_FLAG.get(&ctx), 1);
        assert_eq!(RIVALS_IN_ZONE.get(&ctx), 1, "only clan 1 is counted");
    }

    #[test]
    fn objective_state_loads_and_saves_through_the_open_file() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        const F: u32 = 0x54_0000;
        for p in [0x0049_90d0u32, 0x0049_90d4, 0x0049_90e0, 0x0049_90e4] {
            ctx.wr32(p, 0x0048_e7cc);
        }
        ctx.wr32(0x0049_90cc, 0x0048_e7c7);
        ctx.wr32(0x0052_2244, 0x56_0000);
        crate::savefile::OPEN_FILE.set(&mut ctx, F);
        ctx.wr8(F + 8, 0);
        load_mission(&mut ctx);
        assert!((0..10).all(|i| Objective::at(i).kind(&ctx) == 0xff));
        load_state(&mut ctx);
        save_state(&mut ctx);
    }
}
