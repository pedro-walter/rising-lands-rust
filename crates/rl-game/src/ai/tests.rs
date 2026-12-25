//! Unit tests for the AI ports.

use super::*;
use crate::layout::ai::{ListHeader, SQUAD_HEADS, SQUAD_NEXT_FREE, Squad, Task, task_list};
use crate::layout::map::{MAP_HEIGHT, MAP_WIDTH, TILE_FLAGS_PTR};
use crate::layout::units::{UNITS_PTR, Unit};
use crate::layout::waves::*;
use crate::port::Mem;
use crate::port::testing::FlatBackend;

const H: u32 = 0x60_0000;
const BASE: u32 = 0x61_0000;

#[test]
fn index_lists() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    lists::init(&mut ctx, H, BASE, 3, 8, 1);
    let h = ListHeader::from_addr(H);
    assert_eq!((h.head(&ctx), h.len(&ctx), ctx.rd32(BASE), ctx.rd32(BASE + 16)), (0, 3, 1, u32::MAX));
    assert_eq!(lists::pop_front(&mut ctx, H), 0);
    assert_eq!((h.head(&ctx), h.len(&ctx), ctx.rd32(BASE)), (1, 2, u32::MAX));
    assert_eq!(lists::push_back(&mut ctx, H, 0), 0);
    assert_eq!(lists::push_back(&mut ctx, H, -1), -1);
    // 1 -> 2 -> 0
    assert_eq!(lists::remove(&mut ctx, H, 2), 2);
    assert_eq!(lists::remove(&mut ctx, H, 2), -1);
    assert_eq!((ctx.rd32(BASE + 8), h.len(&ctx)), (0, 2));
    assert_eq!(lists::remove(&mut ctx, H, 1), 1);
    assert_eq!(h.head(&ctx), 0);
    assert_eq!(lists::push_front(&mut ctx, H, 2), 2);
    assert_eq!((h.head(&ctx), ctx.rd32(BASE + 16), h.len(&ctx)), (2, 0, 2));
    lists::init(&mut ctx, H, BASE, 3, 8, 0);
    assert_eq!(lists::pop_front(&mut ctx, H), -1);
    // An empty list: push_back makes the record the head.
    assert_eq!(lists::push_back(&mut ctx, H, 1), 1);
    assert_eq!(h.head(&ctx), 1);
}

#[test]
fn task_find_and_reset() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    task_list(1).set_head(&mut ctx, 4);
    let t4 = Task::at(4);
    t4.set_next(&mut ctx, 7);
    t4.set_kind(&mut ctx, 3);
    let t7 = Task::at(7);
    t7.set_next(&mut ctx, -1);
    t7.set_kind(&mut ctx, 2);
    t7.set_keys(&mut ctx, 0, 5);
    t7.set_keys(&mut ctx, 1, 6);
    // The second key is the first stack argument.
    let sp = ctx.sp();
    ctx.wr32(sp + 4, 6);
    assert_eq!(tasks::find(&mut ctx, 1, 2, 2, 5), (7, 2));
    ctx.wr32(sp + 4, 9);
    assert_eq!(tasks::find(&mut ctx, 1, 2, 2, 5), (-1, 1));
    assert_eq!(tasks::find(&mut ctx, 1, 9, 0, 0), (-1, 2));
    task_list(0).set_head(&mut ctx, -1);
    assert_eq!(tasks::find(&mut ctx, 0, 9, 0, 0), (-1, 9));
    tasks::reset(&mut ctx, 7, 0x55);
    assert_eq!((t7.b5e(&ctx), t7.b5f(&ctx), t7.w14(&ctx), t7.value(&ctx)), (0, 1, 0, 0x55));
}

#[test]
fn squads_alloc_members_free() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    UNITS_PTR.set(&mut ctx, 0x70_0000);
    for k in 0..96 {
        SQUAD_HEADS.set(&mut ctx, k, -1);
    }
    SQUAD_NEXT_FREE.set(&mut ctx, 98);
    assert_eq!(squads::alloc(&mut ctx, 1, 0), 98);
    assert_eq!(SQUAD_NEXT_FREE.get(&ctx), 99);
    assert_eq!(squads::alloc(&mut ctx, 1, 0), 99);
    assert_eq!(SQUAD_NEXT_FREE.get(&ctx), 0);
    assert_eq!((squads::head(&mut ctx, 1, 0), Squad::at(99).next(&ctx)), (99, 98));
    let unit = |s: u32| Unit::from_addr(0x70_0000 + s * Unit::STRIDE);
    unit(3).set_kind(&mut ctx, 5);
    unit(4).set_kind(&mut ctx, 6);
    assert_eq!(squads::add_unit(&mut ctx, 99, 3), 0);
    assert_eq!(squads::add_unit(&mut ctx, 99, 4), 0);
    assert_eq!((Squad::at(99).units(&ctx), unit(4).squad_next(&ctx), unit(4).squad(&ctx)), (2, 3, 99));
    let hi = Squad::at(99).addr & 0xffff_0000;
    assert_eq!(squads::find_kind(&mut ctx, 1, 5), hi | 3);
    assert_eq!(squads::find_kind_in(&mut ctx, 6, 99), hi | 4);
    assert_eq!(squads::find_kind(&mut ctx, 1, 7), 0xffff);
    assert_eq!(squads::find_kind(&mut ctx, 2, 5), 0xffff);
    UNIT_TYPE_MASKS.set(&mut ctx, 5, 1 << 4);
    assert_eq!(squads::find_with_mask(&mut ctx, 1, 4), hi | 3);
    assert_eq!(squads::find_with_mask(&mut ctx, 1, 3), 0xffff);
    assert_eq!(squads::first_unit(&mut ctx, 99), 4);
    assert_eq!(squads::next_unit(&mut ctx), 3);
    assert_eq!(squads::remove_unit(&mut ctx, 99, 7), squads::ERR_NOT_MEMBER);
    assert_eq!(squads::remove_unit(&mut ctx, 99, 3), 0);
    assert_eq!(squads::remove_unit(&mut ctx, 99, 4), 0);
    assert_eq!((Squad::at(99).units(&ctx), Squad::at(99).first_unit(&ctx)), (0, unit(3).squad_next(&ctx)));
    squads::free(&mut ctx, 1, 98);
    assert_eq!((Squad::at(98).used(&ctx), SQUAD_NEXT_FREE.get(&ctx), Squad::at(99).next(&ctx)), (0, 0, -1));
    squads::free(&mut ctx, 1, 99);
    assert_eq!(squads::head(&mut ctx, 1, 0), -1);
    squads::free(&mut ctx, 1, 100);
    // A full table from the hint on.
    SQUAD_NEXT_FREE.set(&mut ctx, 100);
    assert_eq!(squads::alloc(&mut ctx, 0, 0), -1);
}

#[test]
fn clan_settings() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    AI_PHASE_A.set(&mut ctx, 1, 0x11);
    set_phase_a(&mut ctx, 2, 1);
    assert_eq!((AiClan::at(2).phase_value(&ctx), AiClan::at(2).phase(&ctx)), (0x11, 1));
    AiClan::at(1).set_words(&mut ctx, 3, 9);
    assert_eq!(counter(&mut ctx, 1, 3), 9);
    AiClan::at(1).set_d6c(&mut ctx, 0x77);
    assert_eq!(d6c(&mut ctx, 1), 0x77);
    for k in 0..4 {
        AI_PHASE_QUADS.set(&mut ctx, 4 + k, k + 1);
    }
    AI_PHASE_B.set(&mut ctx, 1, 0x21);
    AI_PHASE_C.set(&mut ctx, 1, 0x31);
    set_phase_b(&mut ctx, 3, 1);
    let r = AiClanB::at(3);
    assert_eq!((r.quad(&ctx, 0), r.quad(&ctx, 3), r.d10(&ctx), r.d18(&ctx)), (1, 4, 0x21, 0x31));
    quad_into(&mut ctx, 3, H, H + 4, H + 8);
    assert_eq!((ctx.rd32(H), ctx.rd32(H + 4), ctx.rd32(H + 8)), (1, 2, 3));
    r.set_d1c(&mut ctx, 5);
    assert_eq!(d1c(&mut ctx, 3), 5);
    ClanState::at(2).set_started(&mut ctx, 0x42);
    assert_eq!(clan_state_byte_reg(&mut ctx, 2), 0x42);
    CLAN_STATE_TAIL.set(&mut ctx, 19, 1);
    clear_clan_state_tail(&mut ctx);
    assert_eq!(CLAN_STATE_TAIL.get(&ctx, 19), 0);
    assert_eq!((always_one(&mut ctx), always_zero(&mut ctx), always_zero_b(&mut ctx)), (1, 0, 0));
    assert_eq!(profile_int_default(&mut ctx, 7), 7);
}

#[test]
fn spawn_tile_search() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    MAP_WIDTH.set(&mut ctx, 16);
    MAP_HEIGHT.set(&mut ctx, 16);
    TILE_FLAGS_PTR.set(&mut ctx, 0x68_0000);
    assert_eq!(waves::find_spawn_tile(&mut ctx, 0x0010, 0), 0xffff);
    // Class 0: the ring's first tile, (x-1, y-1).
    SPAWN_TEST.set(&mut ctx, 0, 0);
    assert_eq!(waves::find_spawn_tile(&mut ctx, 0x0505, 0) & 0xffff, 0x0404);
    // Class 1: the first ring's top row is blocked, so its bottom row (y+1) is next.
    SPAWN_TEST.set(&mut ctx, 1, 1);
    for x in 4..=6 {
        ctx.wr8(0x68_0000 + 0x400 + x, 1);
    }
    assert_eq!(waves::find_spawn_tile(&mut ctx, 0x0505, 1) & 0xffff, 0x0604);
    // Kinds 0x10 and 0x11 test bit 1, so bit 0 does not block them.
    SPAWN_TEST.set(&mut ctx, 0x10, 1);
    assert_eq!(waves::find_spawn_tile(&mut ctx, 0x0505, 0x10) & 0xffff, 0x0404);
    // Class 2: never on row 0 or column 0; the corner (1, 1) needs (0, 0) to (1, 1) clear.
    SPAWN_TEST.set(&mut ctx, 2, 2);
    assert_eq!(waves::find_spawn_tile(&mut ctx, 0x0000, 2) & 0xffff, 0x0101);
    // Class 4 accepts anything.
    SPAWN_TEST.set(&mut ctx, 3, 4);
    assert_eq!(waves::find_spawn_tile(&mut ctx, 0x0505, 3) & 0xffff, 0x0404);
}

#[test]
fn spawn_tile_columns() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    MAP_WIDTH.set(&mut ctx, 16);
    MAP_HEIGHT.set(&mut ctx, 16);
    TILE_FLAGS_PTR.set(&mut ctx, 0x68_0000);
    SPAWN_TEST.set(&mut ctx, 1, 1);
    // Block everything but (7, 4): only the right column of ring 2 around (5, 5) reaches it.
    for t in 0..0x10000u32 {
        ctx.wr8(0x68_0000 + t, 1);
    }
    ctx.wr8(0x68_0000 + 0x0407, 0);
    assert_eq!(waves::find_spawn_tile(&mut ctx, 0x0505, 1) & 0xffff, 0x0407);
    ctx.wr8(0x68_0000 + 0x0407, 1);
    ctx.wr8(0x68_0000 + 0x0403, 0);
    assert_eq!(waves::find_spawn_tile(&mut ctx, 0x0505, 1) & 0xffff, 0x0403);
    ctx.wr8(0x68_0000 + 0x0403, 1);
    assert_eq!(waves::find_spawn_tile(&mut ctx, 0x0505, 1), 0xffff);
}

#[test]
fn ending_orders() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    MONSTER_QUEUE_COUNT.set(&mut ctx, 3);
    for i in 0..3 {
        MonsterOrder::at(i).set_counter(&mut ctx, 10 + i);
        MonsterOrder::at(i).set_entry(&mut ctx, 100 + i);
    }
    MONSTER_ORDER_TOTAL.set(&mut ctx, 50);
    ctx.wr32(H, 0);
    ctx.wr32(H + 4, 100);
    waves::end_order(&mut ctx, H);
    assert_eq!(MONSTER_ORDER_TOTAL.get(&ctx), 40);
    assert_eq!((MONSTER_QUEUE_COUNT.get(&ctx), MonsterOrder::at(0).entry(&ctx)), (2, 102));
    ctx.wr32(H, 1);
    ctx.wr32(H + 4, 101);
    waves::end_order(&mut ctx, H);
    assert_eq!((MONSTER_LOST_COUNT.get(&ctx), MONSTER_LOST.get(&ctx, 0)), (1, 101));
    assert_eq!((MONSTER_QUEUE_COUNT.get(&ctx), MONSTER_ORDER_TOTAL.get(&ctx)), (1, 40));
    // An entry not in the queue changes nothing but the lost list.
    ctx.wr32(H + 4, 999);
    waves::end_order(&mut ctx, H);
    assert_eq!((MONSTER_QUEUE_COUNT.get(&ctx), MONSTER_LOST_COUNT.get(&ctx)), (1, 2));
    MONSTER_LOST_COUNT.set(&mut ctx, 16);
    waves::end_order(&mut ctx, H);
    assert_eq!(MONSTER_LOST_COUNT.get(&ctx), 16);
}

#[test]
fn clan_slots() {
    use crate::layout::ai::AiClanB;
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    let r = AiClanB::at(2);
    for i in 0..8 {
        r.set_slots(&mut ctx, i, 0xffff);
    }
    r.set_slots(&mut ctx, 0, 7);
    zones::add_slot(&mut ctx, 2, 9);
    assert_eq!((r.slots(&ctx, 0), r.slots(&ctx, 1)), (7, 9));
    zones::remove_slot(&mut ctx, 2, 0x1_0007);
    assert_eq!(r.slots(&ctx, 0), 7, "compared in 32 bits");
    zones::remove_slot(&mut ctx, 2, 7);
    assert_eq!(r.slots(&ctx, 0), 0xffff);
    for i in 0..8 {
        r.set_slots(&mut ctx, i, i as u16);
    }
    zones::add_slot(&mut ctx, 2, 0x55);
    assert!((0..8).all(|i| r.slots(&ctx, i) == i as u16), "full: nothing stored");
}

#[test]
fn zones_add_and_find() {
    use crate::layout::ai::{AI_ZONE_TABLE_A, AI_ZONE_TABLE_B, AI_ZONES, AiClanC, ai_zone};
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    for i in 0..AI_ZONES {
        ai_zone(1, i).set_tile(&mut ctx, u32::MAX);
    }
    assert_eq!(zones::zone_at(&mut ctx, 1, 0x1010), u32::MAX);
    // Squad 3 gets the zone's index at +0xc.
    assert_eq!(zones::add_zone(&mut ctx, 1, 0x2040, 2, 3), 0);
    assert_eq!(ctx.rd32(Squad::at(3).dc_addr()), 0);
    assert_eq!(zones::add_zone(&mut ctx, 1, 0x2040, 5, 4), 0, "same tile: the existing zone");
    assert_eq!(zones::add_zone(&mut ctx, 1, 0x1010, 1, u32::MAX), 1);
    let z = ai_zone(1, 1);
    assert_eq!((z.squad(&ctx), z.radius(&ctx), z.target_count(&ctx)), (u32::MAX, 1, 0));
    // Inside the square of zone 0 (x 0x3e..=0x42, y 0x1e..=0x22), bounds included.
    assert_eq!(zones::zone_at(&mut ctx, 1, 0x1e3e), 0);
    assert_eq!(zones::zone_at(&mut ctx, 1, 0x2242), 0);
    assert_eq!(zones::zone_at(&mut ctx, 1, 0x2243), u32::MAX);
    assert_eq!(zones::zone_at(&mut ctx, 1, 0x0f11), 1);
    for i in 2..AI_ZONES {
        ai_zone(1, i).set_tile(&mut ctx, i);
    }
    assert_eq!(zones::add_zone(&mut ctx, 1, 0x7777, 1, 1), u32::MAX);

    AI_ZONE_TABLE_A.set(&mut ctx, u32::MAX, 0xaaaa);
    AI_ZONE_TABLE_B.set(&mut ctx, 2, 0xbbbb);
    zones::set_params(&mut ctx, 1, -1);
    assert_eq!(AiClanC::at(1).d0(&ctx), 0xaaaa);
    zones::set_params(&mut ctx, 1, 2);
    assert_eq!(AiClanC::at(1).d8(&ctx), 0xbbbb);
}

#[test]
fn ai_rand_is_park_miller() {
    use crate::layout::ai::AI_RNG_SEED;
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    assert_eq!(zones::rand(&mut ctx, -1), 0);
    assert_eq!(AI_RNG_SEED.get(&ctx), 1);
    assert_eq!(zones::rand(&mut ctx, 1_000_000), 16807);
    assert_eq!(zones::rand(&mut ctx, i32::MAX), 282_475_249);
    assert_eq!(zones::rand(&mut ctx, i32::MIN), 0);
    assert_eq!(AI_RNG_SEED.get(&ctx), u32::MAX, "-(i32::MIN) is i32::MIN, whose signed remainder is -1");
    assert_eq!(zones::rand(&mut ctx, 0), 0);
    assert_eq!(AI_RNG_SEED.get(&ctx), 0, "the bare backend's clock stands at 0");
    zones::empty_hook(&mut ctx);
}

#[test]
fn building_near_a_tile() {
    use crate::layout::buildings::Building;
    use crate::layout::map::TILE_OCCUPANT_PTR;
    const OCC: u32 = 0x60_0000;
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    TILE_OCCUPANT_PTR.set(&mut ctx, OCC);
    let put = |ctx: &mut Ctx, tile: u32, id: u16, owner: u8| {
        ctx.wr16(OCC + tile * 2, 0x8000 | id << 5);
        Building::at(id as u32).set_owner(ctx, owner);
    };
    put(&mut ctx, 0x0203, 5, 1);
    put(&mut ctx, 0x0101, 6, 200);
    put(&mut ctx, 0xfffe, 7, 2);
    // A unit (no 0x8000 bit) is skipped.
    ctx.wr16(OCC + 0x0100 * 2, 0x00e0);
    assert_eq!(zones::building_near(&mut ctx, 1, 0x0203, 0), 5);
    assert_eq!(zones::building_near(&mut ctx, 3, 0x0203, 0), 0xffff, "another owner");
    assert_eq!(zones::building_near(&mut ctx, 2, 0x0202, 1), 6, "owner 200 counts for everyone");
    assert_eq!(zones::building_near(&mut ctx, 2, 0x0303, 0), 0xffff);
    assert_eq!(zones::building_near(&mut ctx, 2, 0xfefd, 4), 7, "clamped to the map");
}

#[test]
fn random_class_1c_tile() {
    use crate::layout::map::TILE_CLASS_PTR;
    const CLASS: u32 = 0x60_0000;
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    TILE_CLASS_PTR.set(&mut ctx, CLASS);
    assert_eq!(crate::map::tiles::random_class_1c_tile(&mut ctx), 0xffff);
    ctx.wr8(CLASS + 0x0305, 0x1c);
    assert_eq!(crate::map::tiles::random_class_1c_tile(&mut ctx), 0x0305);
}

#[test]
fn wave_units_are_rebuilt_from_monstre_ini() {
    // Fix F05: the table a save brought is made again from the INI (it was the emulator's hook).
    let dir = std::env::temp_dir().join(format!("rl-waves-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("MONSTRE.INI"), "[GENERAL]\nGROUPE00 = 1, 2,1\nGROUPE03=2\nGROUPE04=x,1\n").unwrap();
    let mut b = FlatBackend::default().with_files(&dir);
    let mut ctx = b.ctx();
    ctx.wr_bytes(MONSTER_GROUP_KINDS.addr, &[0, 3, 30]); // group value 1 is unit type 3; 2 is out of range
    ctx.wr_bytes(WAVE_UNITS.addr, &[0xee; 16 * 26]);
    ctx.wr_bytes(WAVE_SIZES.addr, &[0xee; 16]);
    waves::rebuild_units(&mut ctx);
    let (mut units, mut sizes) = ([0u8; 16 * 26], [0u8; 16]);
    ctx.rd_bytes(WAVE_UNITS.addr, &mut units);
    ctx.rd_bytes(WAVE_SIZES.addr, &mut sizes);
    let mut want = [0u8; 16 * 26];
    want[3] = 2;
    want[4 * 26 + 3] = 1;
    assert_eq!(units, want);
    assert_eq!(sizes, [2, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    std::fs::remove_dir_all(&dir).unwrap();
}
