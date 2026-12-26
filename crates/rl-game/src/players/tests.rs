//! The players, the clans' acts and questions, and their places behind the bridge.

use super::*;
use crate::layout::players::{CONTROLLER_HUMAN, HostileActs, LocalClan, PLAYERS_PTR, Player, Thefts};
use crate::port::testing::FlatBackend;
use rl_mem::Beyond;

#[test]
fn controller_of_the_black_clan_is_ai() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    alloc_players(&mut ctx);
    player(0).set_controller(&mut ctx, CONTROLLER_HUMAN);
    assert_eq!(controller(&mut ctx, 0), CONTROLLER_HUMAN);
    assert_eq!(controller_reg(&mut ctx, 0x1234_5600), CONTROLLER_HUMAN as u32);
    assert_eq!(controller_reg(&mut ctx, 0x1234_5604), 0x1234_5602);
}

#[test]
fn records_hold_clan_controller_and_net_id() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    alloc_players(&mut ctx);
    init_record(&mut ctx, 2, CONTROLLER_HUMAN);
    set_net_id(&mut ctx, 2, 0xabcd);
    let p = player(2);
    assert_eq!((p.clan(&ctx), p.controller(&ctx), p.net_id(&ctx)), (2, 1, 0xabcd));
}

#[test]
fn hostile_acts_are_counted_and_quiet_pairs_turn_into_grudges() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    count_hostile_act(&mut ctx, 1, 2);
    count_hostile_act(&mut ctx, 1, 2);
    count_hostile_act(&mut ctx, 4, 2);
    count_hostile_act(&mut ctx, 1, 4);
    assert_eq!(hostile_acts(1, 2).count(&ctx), 2);
    assert_eq!(hostile_acts(4, 2).count(&ctx), 0);
    alloc_players(&mut ctx);
    GrudgeEvent::at(GRUDGE_QUIET).set_threshold(&mut ctx, 100);
    TICK_COUNTER.set(&mut ctx, 1999);
    quiet_grudges(&mut ctx);
    assert_eq!(hostile_acts(1, 2).count(&ctx), 2, "only on every 2000th tick");
    TICK_COUNTER.set(&mut ctx, 4000);
    quiet_grudges(&mut ctx);
    assert_eq!(hostile_acts(1, 2).count(&ctx), 0);
    // Each of the 12 quiet pairs fired the event once: its counter is 11 + 1 (pair 1-2 had acts).
    assert_eq!(GrudgeEvent::at(GRUDGE_QUIET).counter(&ctx), 11);
    stub(&mut ctx);
}

#[test]
fn pair_flags_are_zero_or_one() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    pair_flag_of(1, 2).set_ticks(&mut ctx, 0x100);
    assert_eq!((pair_flag(&mut ctx, 1, 2), pair_flag(&mut ctx, 1, 1), pair_flag(&mut ctx, 2, 2)), (1, 0, 0));
}

#[test]
fn diplomacy_is_saved_and_restored() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    alloc_players(&mut ctx);
    player(1).set_ally_mask(&mut ctx, 0x0d);
    player(3).set_attitude(&mut ctx, 2, -17);
    player(3).set_controller(&mut ctx, CONTROLLER_HUMAN);
    save_diplomacy(&mut ctx);
    assert_eq!(ctx.state().players.saved[1].ally_mask, 0x0d);
    assert_eq!(ctx.state().players.saved[3].attitude[2], -17);
    assert_eq!(ctx.state().players.saved[3].controller, 0, "only masks and attitudes");
    player(1).set_ally_mask(&mut ctx, 0);
    player(3).set_attitude(&mut ctx, 2, 5);
    restore_diplomacy(&mut ctx);
    assert_eq!((player(1).ally_mask(&ctx), player(3).attitude(&ctx, 2)), (0x0d, -17));
}

#[test]
fn free_players_frees_both_tables() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    let live = crate::memory::alloc_locked(&mut ctx, 0x14);
    let saved = crate::memory::alloc_locked(&mut ctx, 0x14);
    PLAYERS_PTR.set(&mut ctx, live);
    SAVED_PLAYERS_PTR.set(&mut ctx, saved);
    free_players(&mut ctx);
    assert_eq!(ctx.host().heap.size(live), None);
    assert_eq!(ctx.host().heap.size(saved), None);
}

#[test]
fn pair_flags_count_down_and_the_list_owners_last_one_raises_a_grudge() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    alloc_players(&mut ctx);
    crate::layout::units::LIST_OWNER.set(&mut ctx, 0);
    pair_flag_of(0, 1).set_ticks(&mut ctx, 1);
    pair_flag_of(0, 2).set_ticks(&mut ctx, 2);
    pair_flag_of(1, 1).set_ticks(&mut ctx, 3);
    pair_flags_tick(&mut ctx);
    // The list owner's pair reached 0 (and was the grudge's), the others counted down once.
    assert_eq!([(0, 1), (0, 2), (1, 1)].map(|(a, b)| pair_flag_of(a, b).ticks(&ctx)), [0, 1, 2]);
}

#[test]
fn a_save_file_loads_the_masks_again_when_it_is_old() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    alloc_players(&mut ctx);
    player(1).set_ally_mask(&mut ctx, 5);
    // Version 4: no saved copy in the file, so the live masks are copied into it.
    load(&mut ctx, 4);
    assert_eq!(ctx.state().players.saved[1].ally_mask, 5);
    // A save file with no open file reads nothing; the version 5 path does not copy.
    load(&mut ctx, 5);
    save(&mut ctx);
}

#[test]
fn the_player_tables_are_allocated() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    alloc_players(&mut ctx);
    assert_ne!(PLAYERS_PTR.get(&ctx), 0);
    assert_ne!(SAVED_PLAYERS_PTR.get(&ctx), 0);
}

#[test]
fn a_new_game_sets_up_four_clans() {
    use crate::layout::players::CONTROLLER_AI;
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    alloc_players(&mut ctx);
    player(2).set_ally_mask(&mut ctx, 0xff);
    player(1).set_attitude(&mut ctx, 3, 9);
    pair_flag_of(1, 1).set_ticks(&mut ctx, 5);
    init_new_game(&mut ctx);
    assert_eq!((controller(&mut ctx, 0), controller(&mut ctx, 1), controller(&mut ctx, 3)), (1, CONTROLLER_AI, 2));
    assert_eq!(player(3).clan(&ctx), 3);
    assert_eq!(player(2).ally_mask(&ctx), 0);
    assert_eq!(player(1).attitude(&ctx, 3), 0);
    assert_eq!(pair_flag_of(1, 1).ticks(&ctx), 0);
    assert_eq!(ctx.state().players.saved[2].ally_mask, 4);
    assert_eq!(LocalClan::at(0).new_game(&ctx), 1);
}

/// Any bytes in the original's places go into the structs, and come back but for what is changed.
#[test]
fn every_byte_goes_to_the_originals_place_and_back() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    alloc_players(&mut ctx);
    // Everything but the pointers between the hostile acts and the pair flags.
    let places = [
        (PLAYERS_PTR.get(&ctx), 0x64),
        (SAVED_PLAYERS_PTR.get(&ctx), 0x64),
        (0x508040, 0x68),
        (0x5080b0, 0x40),
        (0x4e19bc, 4),
        (0x497288, 22 * 16),
    ];
    let byte = |place: usize, i: usize| (place * 41 + i * 7 + 1) as u8;
    let read = |ctx: &mut Ctx| {
        ctx.with_memory(|ctx| {
            places.map(|(at, n)| {
                let mut v = vec![0; n];
                ctx.rd_bytes(at, &mut v);
                v
            })
        })
    };
    let mut want: [Vec<u8>; 6] = from_fn(|p| (0..places[p].1).map(|i| byte(p, i)).collect());
    ctx.with_memory(|ctx| places.iter().zip(&want).for_each(|((at, _), v)| ctx.wr_bytes(*at, v)));
    let word = |p: usize, i: usize| u16::from_le_bytes([byte(p, i), byte(p, i + 1)]);
    let dword = |p: usize, i: usize| word(p, i) as u32 | (word(p, i + 2) as u32) << 16;
    let p = player(3);
    assert_eq!((p.clan(&ctx), p.controller(&ctx), p.ally_mask(&ctx)), (byte(0, 60), byte(0, 61), byte(0, 66)));
    assert_eq!((p.net_id(&ctx), p.attitude(&ctx, 2) as u16), (dword(0, 68), word(0, 76)));
    assert_eq!(ctx.state().players.saved[4].net_id, dword(1, 88));
    assert_eq!((LocalClan::at(0).new_game(&ctx), LIST_OWNER.get(&ctx)), (byte(2, 0), byte(2, 1)));
    assert_eq!((hostile_acts(3, 4).count(&ctx), pair_flag_of(2, 1).ticks(&ctx)), (dword(2, 4 + 76), dword(3, 36)));
    let e = GrudgeEvent::at(21);
    assert_eq!(
        (Thefts::at(3).left(&ctx), e.everyone(&ctx), e.threshold(&ctx)),
        (byte(4, 3), byte(5, 340), dword(5, 348))
    );
    // One field of each changes, all other bytes stay.
    p.set_ally_mask(&mut ctx, 0x11);
    ctx.state_mut().players.saved[1].ally_mask = 0x22;
    LIST_OWNER.set(&mut ctx, 0x33);
    hostile_acts(0, 1).set_count(&mut ctx, 0x4444_4444);
    pair_flag_of(3, 3).set_ticks(&mut ctx, 0x5555_5555);
    Thefts::at(2).set_left(&mut ctx, 0x66);
    e.set_counter(&mut ctx, 0x7777_7777);
    for (place, at, bytes) in [
        (0, 66, &[0x11][..]),
        (1, 26, &[0x22]),
        (2, 1, &[0x33]),
        (2, 8, &[0x44; 4]),
        (3, 60, &[0x55; 4]),
        (4, 2, &[0x66]),
        (5, 344, &[0x77; 4]),
    ] {
        want[place][at..at + bytes.len()].copy_from_slice(bytes);
    }
    assert_eq!(read(&mut ctx), want);
}

/// The original checks no clan where it sets up a record or asks for an attitude: past the four attitudes comes the
/// next record, past the five records the heap.
#[test]
fn a_clan_without_a_record_has_the_bytes_after_the_records() {
    use crate::diplomacy::{attitude, set_attitude};
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    alloc_players(&mut ctx);
    let block = crate::memory::alloc_locked(&mut ctx, 0x2000);
    let live = PLAYERS_PTR.get(&ctx);
    let at = live + 0xff * 0x14;
    assert!((block..block + 0x2000).contains(&at));
    init_record(&mut ctx, 0xff, 2);
    set_net_id(&mut ctx, 0xff, 0x0403_0201);
    set_attitude(&mut ctx, 0xff, 1, -2);
    assert_eq!((ctx.rd8(at), ctx.rd8(at + 1), ctx.rd32(at + 8), ctx.rd16(at + 0xe)), (0xff, 2, 0x0403_0201, 0xfffe));
    assert_eq!(attitude(&mut ctx, 0xff, 1), -2);
    // The fifth attitude is the clan number and the controller of the next record.
    init_record(&mut ctx, 2, 1);
    assert_eq!(attitude(&mut ctx, 1, 4), 0x102);
    set_attitude(&mut ctx, 1, 4, 0x203);
    assert_eq!((player(2).clan(&ctx), player(2).controller(&ctx)), (3, 2));
    // Clan 5 and more: the saved copy, which a struct owns as well.
    let saved = SAVED_PLAYERS_PTR.get(&ctx);
    let clan = (saved - live) / 0x14;
    let off = clan * 0x14 + 0xc - (saved - live);
    set_attitude(&mut ctx, clan as u8 + 1, 0, 0x0b0a);
    let copy = ctx.state().players.saved[0].to_bytes();
    let second = ctx.state().players.saved[1].to_bytes();
    let all = [copy, second].concat();
    assert_eq!(all[off as usize + 0x14..][..2], [0x0a, 0x0b]);
}

/// The tables at fixed addresses go on into what follows them.
#[test]
fn the_fixed_tables_end_in_the_memory_after_them() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    ctx.wr32(0x5080f0, 1);
    ctx.wr8(0x4e19c0, 7);
    assert_eq!((pair_flag(&mut ctx, 4, 0), pair_flag(&mut ctx, 3, 3), Thefts::at(4).left(&ctx)), (1, 0, 7));
    ctx.wr32(0x4973e8 + 0xc, 100);
    crate::diplomacy::grudge(&mut ctx, 0, 1, 22);
    assert_eq!(ctx.rd32(0x4973e8 + 8), 1, "the counter of event 22");
}

/// Past the end of an owned table may lie another one: then its struct has the value, and gets it.
#[test]
fn a_table_ends_in_another_owned_one() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    // Behind the local clan come the hostile acts.
    let past = LocalClan::at(1);
    HostileActs::at(0).set_count(&mut ctx, 0x0403_0201);
    assert_eq!((past.new_game(&ctx), past.clan(&ctx)), (1, 2));
    past.set_clan(&mut ctx, 9);
    assert_eq!(HostileActs::at(0).count(&ctx), 0x0403_0901);
    assert_eq!(ctx.with_memory(|ctx| past.clan(ctx)), 9, "the memory has the state here");
    // Behind them the pointer to the records, behind the thefts the memory: no struct's.
    ctx.wr8(0x4e19c0, 7);
    assert_eq!((HostileActs::at(25).count(&ctx), Thefts::at(4).left(&ctx)), (0, 7));
    // The records lie in front of the saved copy, and that before what the heap gives next.
    alloc_players(&mut ctx);
    let block = crate::memory::alloc_locked(&mut ctx, 0x100);
    let live = PLAYERS_PTR.get(&ctx);
    let saved = SAVED_PLAYERS_PTR.get(&ctx);
    let clan = (saved - live).div_ceil(Player::STRIDE);
    let off = live + clan * Player::STRIDE - saved;
    player(clan).set_net_id(&mut ctx, 0x1112_1314);
    let copy: Vec<u8> = ctx.state().players.saved.iter().flat_map(|p| p.to_bytes()).collect();
    assert_eq!(copy[off as usize + 8..][..4], [0x14, 0x13, 0x12, 0x11]);
    assert_eq!(player(clan).net_id(&ctx), 0x1112_1314);
    // Half in the copy, half behind it.
    let end = ctx.host().heap.block(saved).expect("allocated").1;
    ctx.wr_beyond(end - 2, &[1, 2, 3, 4]);
    let mut b = [0; 4];
    ctx.rd_beyond(end - 2, &mut b);
    assert_eq!((b, ctx.rd16(end)), ([1, 2, 3, 4], 0x0403));
    let clan = (block - live).div_ceil(Player::STRIDE);
    player(clan).set_clan(&mut ctx, 0x55);
    assert_eq!(in_memory(&ctx, clan).clan, 0x55);
}

/// A block that is freed is the heap's next user's, although its pointer still leads there.
#[test]
fn freed_records_are_nobodys() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    alloc_players(&mut ctx);
    player(1).set_net_id(&mut ctx, 0x0102_0304);
    let blocks = [PLAYERS_PTR.get(&ctx), SAVED_PLAYERS_PTR.get(&ctx)];
    free_players(&mut ctx);
    assert_eq!(ctx.rd32(blocks[0] + 0x14 + 8), 0x0102_0304, "the bytes stay in the freed blocks");
    // The heap keeps freed blocks back for a while.
    let heap = ctx.host().heap;
    while let Some((a, n)) = heap.quarantine.pop_front() {
        heap.free_blocks.insert(a, n);
    }
    let next = [(); 2].map(|()| ctx.host().heap.alloc(0x64));
    assert!(blocks.iter().all(|b| next.contains(b)), "{next:x?} for {blocks:x?}");
    for b in blocks {
        ctx.wr_bytes(b, &[0x77; 0x64]);
    }
    ctx.with_memory(|ctx| blocks.iter().for_each(|b| ctx.wr8(*b, 0x78)));
    assert_eq!(blocks.map(|b| ctx.rd16(b)), [0x7778; 2], "the next user's bytes stay");
    assert_eq!((ctx.state().players.records.len(), ctx.state().players.saved.len()), (0, 0));
    alloc_players(&mut ctx);
    assert_eq!((ctx.state().players.records.len(), ctx.state().players.saved.len()), (5, 5));
    assert_ne!(PLAYERS_PTR.get(&ctx), blocks[0]);
}
