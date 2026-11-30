//! Unit tests for the AI ports.

use super::*;
use crate::layout::ai::{ListHeader, SQUAD_HEADS, SQUAD_NEXT_FREE, Squad, TASK_LISTS, Task};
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
    let list = TASK_LISTS + 0x10;
    ctx.wr32(list, 4);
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
    ctx.wr32(TASK_LISTS, u32::MAX);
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
    ctx.wr32(AI_PHASE_A + 4, 0x11);
    set_phase_a(&mut ctx, 2, 1);
    assert_eq!((AiClan::at(2).phase_value(&ctx), AiClan::at(2).phase(&ctx)), (0x11, 1));
    AiClan::at(1).set_words(&mut ctx, 3, 9);
    assert_eq!(counter(&mut ctx, 1, 3), 9);
    AiClan::at(1).set_d6c(&mut ctx, 0x77);
    assert_eq!(d6c(&mut ctx, 1), 0x77);
    for k in 0..4 {
        ctx.wr32(AI_PHASE_QUADS + 0x10 + k * 4, k + 1);
    }
    ctx.wr32(AI_PHASE_B + 4, 0x21);
    ctx.wr32(AI_PHASE_C + 4, 0x31);
    set_phase_b(&mut ctx, 3, 1);
    let r = AiClanB::at(3);
    assert_eq!((r.quad(&ctx, 0), r.quad(&ctx, 3), r.d10(&ctx), r.d18(&ctx)), (1, 4, 0x21, 0x31));
    quad_into(&mut ctx, 3, H, H + 4, H + 8);
    assert_eq!((ctx.rd32(H), ctx.rd32(H + 4), ctx.rd32(H + 8)), (1, 2, 3));
    r.set_d1c(&mut ctx, 5);
    assert_eq!(d1c(&mut ctx, 3), 5);
    ctx.wr8(ClanState::BASE + 0x20, 0x42);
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
