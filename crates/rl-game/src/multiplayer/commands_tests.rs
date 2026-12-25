//! Each command does what a direct call of its function does with the block's arguments: the two
//! runs, on copies of the same game, must leave the same memory.

use super::commands::run_command;
use crate::bridge::State;
use crate::buildings::test_world::*;
use crate::layout::sprites::RECORD_PTRS;
use crate::layout::trade::{OFFER_STOCK, OFFER_UNITS, PARTNER, SLOTS, STOCK_ROW, UNIT_ROW, WANT_STOCK, WANT_UNITS};
use crate::layout::units::{LIST_OWNER, unit};
use crate::port::testing::FlatBackend;
use crate::port::{Ctx, Mem};
use crate::units::squad_orders as squad;
use crate::{buildings, diplomacy, lists, trade, units};

const BLOCKS_AT: u32 = 0x6f_0000;
/// The buildings of the game: the player's two (a house and a store), another clan's and a
/// computer's.
const MINE: u16 = 1;
const STORE: u16 = 2;
const THEIRS: u16 = 3;
const ENEMY: u16 = 4;
/// Units of each type in the player's list, in order.
const KINDS: [u8; 8] = [4, 7, 0xe, 9, 4, 1, 0xb, 2];

/// A game with the player's units picked, buildings of both sides, a barter between the player and
/// clan 1, and something in every list a command reads.
fn game() -> FlatBackend {
    let mut b = town();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    for clan in 0..4 {
        c.wr32(RECORD_PTRS + clan * 4, BLOCKS_AT + clan * 0x20);
    }
    let mine = house(c, MINE, HUMAN, 1, 0x1010);
    let store = house(c, STORE, HUMAN, 2, 0x1414);
    let theirs = house(c, THEIRS, OTHER, 1, 0x2020);
    house(c, ENEMY, AI, 4, 0x2828);
    for i in 0..10 {
        for clan in 0..4 {
            c.wr16(SLOTS + clan * 0x14 + i * 2, 0xffff);
        }
    }
    c.wr16(SLOTS, MINE);
    c.wr16(SLOTS + 0x14, THEIRS);
    for (i, kind) in (0..).zip(KINDS) {
        let u = put(c, 10 + i, HUMAN, kind, 0x0c05 + i);
        u.set_health(c, 50);
        lists::walk::add_to_list(c, 10 + i, HUMAN);
    }
    // Members of the slot buildings.
    member(c, mine, 30, 4, 0x1011);
    member(c, mine, 31, 5, 0x1012);
    member(c, store, 32, 4, 0x1415);
    member(c, theirs, 40, 4, 0x2021);
    put(c, 41, AI, 4, 0x2829);
    put(c, 42, OTHER, 4, 0x2022);
    PARTNER.set(c, HUMAN as u32, OTHER);
    PARTNER.set(c, OTHER as u32, HUMAN);
    for (at, row) in [(OFFER_UNITS, UNIT_ROW), (WANT_UNITS, UNIT_ROW)] {
        c.wr16(at + HUMAN as u32 * row + 4 * 2, 2);
        c.wr16(at + HUMAN as u32 * row + 5 * 2, 1);
    }
    for at in [OFFER_STOCK, WANT_STOCK] {
        c.wr16(at + HUMAN as u32 * STOCK_ROW + 2, 3);
    }
    b
}

fn image(b: &FlatBackend) -> Vec<u8> {
    let mut v = vec![0; (rl_mem::IMAGE_END - rl_mem::IMAGE_BASE) as usize];
    b.rd_bytes(rl_mem::IMAGE_BASE, &mut v);
    v
}

/// The game now: its memory, and what structs own.
fn copy(b: &FlatBackend) -> (Vec<u8>, State) {
    (image(b), b.state.clone())
}

/// The first addresses where the two games differ.
fn differences(a: &[u8], b: &[u8]) -> Vec<u32> {
    (0..a.len()).filter(|&i| a[i] != b[i]).take(8).map(|i| rl_mem::IMAGE_BASE + i as u32).collect()
}

/// Runs command `words` of the player in one game and `direct` in another. Both must leave the same
/// memory, the record block cleared; `direct` must have changed something (else the comparison says
/// nothing).
fn same_as_after(prepare: impl Fn(&mut Ctx), words: [u16; 5], direct: impl Fn(&mut Ctx)) {
    let (mut a, mut b) = (game(), game());
    for g in [&mut a, &mut b] {
        let mut ctx = g.ctx();
        prepare(&mut ctx);
        for (i, w) in (0..).zip(words) {
            ctx.wr16(BLOCKS_AT + i * 2, w);
        }
    }
    let before = copy(&b);
    {
        let mut ctx = b.ctx();
        direct(&mut ctx);
        assert!(changed(&ctx, &before), "command {:#x} changes nothing here", words[0]);
        for i in 0..5 {
            ctx.wr16(BLOCKS_AT + i * 2, 0);
        }
    }
    run_command(&mut a.ctx(), HUMAN);
    assert_eq!(differences(&image(&a), &image(&b)), [0u32; 0], "command {:#x}", words[0]);
    assert_eq!(a.state, b.state, "command {:#x}", words[0]);
}

fn changed(ctx: &Ctx, before: &(Vec<u8>, State)) -> bool {
    let mut now = vec![0; before.0.len()];
    ctx.rd_bytes(rl_mem::IMAGE_BASE, &mut now);
    now != before.0 || *ctx.state() != before.1
}

fn plain(words: [u16; 5], direct: impl Fn(&mut Ctx)) {
    same_as_after(|_| {}, words, direct);
}

/// The player's selected building is [`MINE`], of type `kind`.
fn select_building(c: &mut Ctx, kind: u8) {
    crate::layout::buildings::Building::at(MINE as u32).set_kind(c, kind);
    crate::layout::buildings::CLAN_BUILDING.set(c, HUMAN as u32, MINE);
}

fn fields(c: &mut Ctx) {
    lists::walk::set_fields_all(c, HUMAN, 3, 0x0207, 9);
}

fn drop_selection(c: &mut Ctx) {
    lists::leave_all_of(c, HUMAN);
    buildings::clear_selected(c, HUMAN);
}

#[test]
fn selecting_commands_replace_the_selection() {
    // no-assert: `plain` compares the two games (in `same_as_after`)
    // 1: the units in a rectangle; 2: a building; 3: nothing.
    plain([1, 0x0c, 0x05, 0, 0], |c| {
        drop_selection(c);
        units::select::select_in_rect(c, HUMAN, 0x0c, 0x05);
    });
    plain([2, MINE, 0, 0, 0], |c| {
        drop_selection(c);
        buildings::events::claim_clan_slot(c, MINE);
    });
    plain([3, 0, 0, 0, 0], drop_selection);
    plain([0xc, 7, 0, 0, 0], |c| {
        buildings::clear_selected(c, HUMAN);
        lists::leave_all_of(c, HUMAN);
        squad::collect_list(c, HUMAN, 7);
    });
    plain([0x24, 30, 0, 0, 0], |c| {
        buildings::clear_selected(c, HUMAN);
        lists::walk::add_to_list(c, 30, HUMAN);
    });
}

#[test]
fn orders_to_a_tile_or_target_reach_the_picked_units() {
    // no-assert: `plain` compares the two games (in `same_as_after`)
    plain([4, 2, 0x1515, 0, 0], |c| squad::order_build(c, HUMAN, 2, 0x1515));
    plain([5, 0x1516, 0, 0, 0], |c| squad::order_send_to(c, HUMAN, 0x1516));
    plain([6, 0x1517, 3, 0x0207, 9], |c| {
        squad::order_state_5_below(c, HUMAN, 0x1517);
        fields(c);
    });
    plain([7, 0x1518, 3, 0x0207, 9], |c| {
        squad::order_state_5(c, HUMAN, 0x1518);
        fields(c);
    });
    plain([8, 0x1519, 3, 0x0207, 9], |c| {
        squad::order_state_12(c, HUMAN, 0x1519);
        fields(c);
    });
    plain([0x12, 0x151a, 0, 0, 0], |c| squad::order_state_10(c, HUMAN, 0x151a));
    plain([0x13, THEIRS, 3, 0x0207, 9], |c| {
        squad::order_state_14(c, HUMAN, THEIRS);
        fields(c);
    });
    plain([0x14, 1, 41, 0, 0], |c| squad::order_state_f(c, HUMAN, 1, 41));
    plain([0x14, 3, THEIRS, 0, 0], |c| squad::order_state_f(c, HUMAN, 3, THEIRS));
    plain([0x15, THEIRS, 0, 0, 0], |c| lists::walk::enter_changed(c, HUMAN, THEIRS));
    plain([0x16, 5, 1, 41, 0], |c| lists::walk::start_first_type_4(c, HUMAN, 5, 1, 41));
    plain([0x20, 0x151b, 0, 0, 0], |c| lists::walk::send_type_0e(c, HUMAN, 0x151b));
    plain([0x22, 0, THEIRS, 2, 0], |c| squad::order_theft(c, HUMAN, THEIRS, 2));
    plain([0x10, 1, 41, 0, 0], |c| squad::order_state_13(c, HUMAN, 41));
    plain([0x10, 3, THEIRS, 0, 0], |c| squad::order_enter_building(c, HUMAN, THEIRS));
}

#[test]
fn an_unknown_way_of_command_0x10_does_nothing() {
    let mut b = game();
    let mut ctx = b.ctx();
    ctx.wr16(BLOCKS_AT, 0x10);
    ctx.wr16(BLOCKS_AT + 2, 2);
    ctx.wr16(BLOCKS_AT + 4, THEIRS);
    let mut before = copy(&game());
    // The record block is all that changes, back to what it was.
    let at = (BLOCKS_AT - rl_mem::IMAGE_BASE) as usize;
    before.0[at..at + 10].fill(0);
    run_command(&mut ctx, HUMAN);
    assert!(!changed(&ctx, &before));
}

#[test]
fn command_0xe_attacks_or_retargets_the_selected_building() {
    let none = |c: &mut Ctx| crate::layout::buildings::CLAN_BUILDING.set(c, HUMAN as u32, 0xffff);
    same_as_after(none, [0xe, 1, 41, 0, 0], |c| squad::order_attack(c, HUMAN, 1, 41));
    same_as_after(|c| select_building(c, 1), [0xe, 3, THEIRS, 0, 0], |c| buildings::set_target(c, HUMAN, 3, THEIRS));
}

#[test]
fn group_commands_and_tags() {
    // no-assert: `plain` compares the two games (in `same_as_after`)
    plain([9, 10, 2, 41, 0], |c| units::gather::group_command(c, 10, 2, 41));
    plain([0xb, 6, 0, 0, 0], |c| lists::tag_listed_units(c, HUMAN, 6));
}

#[test]
fn building_commands() {
    plain([0xa, STORE, 0, 0, 0], |c| buildings::lifecycle::collapse(c, STORE, HUMAN));
    same_as_after(|c| select_building(c, 0xf), [0xf, 0, 0, 0, 0], |c| buildings::roster::demote_building(c, HUMAN));
    same_as_after(|c| select_building(c, 1), [0x11, 4, 0, 0, 0], |c| buildings::orders::order_unit(c, 4, HUMAN));
    plain([0x21, STORE, 0, 0, 0], |c| {
        buildings::events::remove_building(c, STORE as u32);
    });
    plain([0x23, 2, 0, 0, 0], |c| buildings::upkeep::start_section(c, HUMAN, 2));
    // Only a selected building with field 0x104 at 3 has a storage to end.
    let storing = |c: &mut Ctx| {
        select_building(c, 1);
        crate::layout::buildings::Building::at(MINE as u32).set_field_104(c, 3);
    };
    same_as_after(storing, [0x27, STORE, 0, 0, 0], |c| buildings::pass::storage_ended(c, HUMAN, STORE));
    let listed = |c: &mut Ctx| {
        let list = crate::layout::units::UnitList::at(HUMAN as u32);
        list.set_len(c, 1);
        c.wr16(list.addr + 2, 10);
        // Only a hungry unit flees.
        unit(c, 10).set_rations(c, 0);
    };
    same_as_after(listed, [0x25, 0, 0, 0, 0], |c| units::lifecycle::flee_clan_workers(c, HUMAN));
}

#[test]
fn barter_commands() {
    // no-assert: `plain` compares the two games (in `same_as_after`)
    plain([0x17, OTHER as u16, 0, 0, 0], |c| trade::swap::finish(c, HUMAN, OTHER));
    plain([0x18, 0, 0, 0, 0], |c| trade::reset_partner(c, HUMAN));
    plain([0x19, 0, 0, 0, 0], |c| trade::hand_over_offered_units(c, HUMAN));
    plain([0x1a, 2, 1, 0, 0], |c| trade::flow::pick_add(c, HUMAN, 2, 1));
    plain([0x1b, 1, 0, 0, 0], |c| trade::take_offered(c, HUMAN, 1));
    plain([0x1c, 1, 0, 0, 0], |c| trade::take_wanted(c, HUMAN, 1));
    plain([0x1f, 1, 0, 0, 0], |c| trade::set_side(c, HUMAN, 1));
}

#[test]
fn alliance_commands() {
    // no-assert: `plain` compares the two games (in `same_as_after`)
    plain([0x1d, OTHER as u16, 0, 0, 0], |c| squad::toggle_ally(c, HUMAN, OTHER));
    // The first and second clan of the alliance come from the block.
    plain([0x26, OTHER as u16, AI as u16, 0, 0], |c| diplomacy::make_allies(c, OTHER, AI));
}

#[test]
fn only_the_players_own_quit_command_changes_its_screen() {
    plain([0xd, 0, 0, 0, 0], |c| crate::screen::change::set_screen(c, HUMAN, 0x10));
    let mut b = game();
    let mut ctx = b.ctx();
    LIST_OWNER.set(&mut ctx, OTHER);
    ctx.wr16(BLOCKS_AT, 0xd);
    let mut before = copy(&game());
    before.1.local.clan.clan = OTHER;
    // The record block is all that changes, back to what it was.
    let at = (BLOCKS_AT - rl_mem::IMAGE_BASE) as usize;
    before.0[at..at + 10].fill(0);
    run_command(&mut ctx, HUMAN);
    assert!(!changed(&ctx, &before));
}

#[test]
fn a_command_out_of_range_only_clears_the_block() {
    for command in [0, 0x1e, 0x28, 0xffff] {
        let mut b = game();
        let mut ctx = b.ctx();
        let c = &mut ctx;
        for (i, w) in (0..).zip([command, 1, 2, 3, 4]) {
            c.wr16(BLOCKS_AT + i * 2, w);
        }
        c.wr16(BLOCKS_AT + 10, 0x77);
        let mut before = copy(&game());
        let at = (BLOCKS_AT - rl_mem::IMAGE_BASE) as usize;
        before.0[at + 10] = 0x77;
        run_command(c, HUMAN);
        assert!(!changed(c, &before), "{command:#x}");
    }
    // Another clan's block is left alone.
    let mut b = game();
    let mut ctx = b.ctx();
    ctx.wr16(BLOCKS_AT + 0x20, 3);
    run_command(&mut ctx, HUMAN);
    assert_eq!((ctx.rd16(BLOCKS_AT + 0x20), unit(&ctx, 10).list_flag(&ctx)), (3, 1));
}
