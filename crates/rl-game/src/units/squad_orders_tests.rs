//! Tests of the orders to a whole clan's list and the few other clan-wide functions of
//! [`super::squad_orders`].

use super::squad_orders::*;
use crate::buildings::test_world::*;
use crate::layout::TICK_COUNTER;
use crate::layout::messages::{EVENT_TEXT_OFFSET, MSG_READ, Message};
use crate::layout::sound::BANK_C;
use crate::layout::units::{LIST_OWNER, Unit, UnitList, unit};
use crate::port::testing::FlatBackend;
use crate::port::{Ctx, Mem};

const HERE: u16 = 0x1010;
const DEST: u16 = 0x2020;
const HOUSE: u16 = 0x1818;
/// The building's id.
const B: u16 = 3;
/// The units in the list of the human clan: one of its own, one dead, one of another clan and a
/// second of its own.
const MINE: u16 = 1;
const DEAD: u16 = 2;
const THEIRS: u16 = 3;
const SECOND: u16 = 4;
/// What the orders must leave alone.
const UNTOUCHED: u8 = 7;

/// Adds the sounds `codes` of each of the unit types `kinds` to the unit bank.
fn sounds(ctx: &mut Ctx, kinds: &[u8], codes: &[u32]) {
    let mut n = ctx.rd16(BANK_C + 4) as u32;
    let at = ctx.rd32(BANK_C + 0xc);
    for &k in kinds {
        for &c in codes {
            ctx.wr32(at + n * 12, (k as u32) << 16 | c << 8);
            n += 1;
        }
    }
    ctx.wr16(BANK_C + 4, n as u16);
}

fn set_list(ctx: &mut Ctx, clan: u8, slots: &[u16]) {
    let l = UnitList::at(clan as u32);
    l.set_len(ctx, slots.len() as u16);
    for (i, &s) in (0..).zip(slots) {
        ctx.wr16(l.addr + 2 + i * 2, s);
    }
}

fn listed(ctx: &Ctx, clan: u8) -> Vec<u16> {
    let l = UnitList::at(clan as u32);
    (0..l.len(ctx) as u32).map(|i| ctx.rd16(l.addr + 2 + i * 2)).collect()
}

/// The four units of the module docs, of type `kind`, and a finished building of `building`.
fn party(ctx: &mut Ctx, kind: u8, building: u8) {
    for (slot, owner) in [(MINE, HUMAN), (DEAD, HUMAN), (THEIRS, OTHER), (SECOND, HUMAN)] {
        put(ctx, slot, owner, kind, HERE + slot);
    }
    unit(ctx, DEAD as u32).set_state(ctx, 0);
    set_list(ctx, HUMAN, &[DEAD, MINE, THEIRS, SECOND]);
    house(ctx, B, OTHER, building, HOUSE);
    sounds(ctx, &[kind], &[0x8, 0xa, 0xb, 0xe, 0xf, 0x11, 0x13, 0x16, 0x17, 0x19, 0x1b, 0x1c, 0x24]);
}

fn states(ctx: &Ctx) -> [u8; 4] {
    [MINE, DEAD, THEIRS, SECOND].map(|s| unit(ctx, s as u32).state(ctx))
}

/// The code of the sound each unit plays.
fn heard(ctx: &Ctx) -> [Option<u32>; 4] {
    [MINE, DEAD, THEIRS, SECOND].map(|s| sound_of(ctx, unit(ctx, s as u32)).map(|(k, _)| k >> 8))
}

/// Runs `order` on a fresh party and returns the states and the sounds.
fn run(kind: u8, building: u8, order: impl FnOnce(&mut Ctx)) -> (FlatBackend, [u8; 4], [Option<u32>; 4]) {
    let mut b = town();
    let mut ctx = b.ctx();
    party(&mut ctx, kind, building);
    order(&mut ctx);
    let out = (states(&ctx), heard(&ctx));
    (b, out.0, out.1)
}

#[test]
fn orders_without_an_owner_filter_reach_every_live_unit_of_the_list() {
    for (state, dest, order) in [
        (0x14, HOUSE, (|c| order_state_14(c, HUMAN, B)) as fn(&mut Ctx)),
        (0x12, DEST, |c| order_state_12(c, HUMAN, DEST)),
        (0xf, DEST, |c| {
            put(c, 5, OTHER, 0, DEST);
            order_state_f(c, HUMAN, 1, 5);
        }),
        (0xf, HOUSE, |c| order_state_f(c, HUMAN, 3, B)),
    ] {
        let (mut b, states, heard) = run(1, 2, order);
        let ctx = b.ctx();
        assert_eq!(states, [state, 0, state, state]);
        for s in [MINE, THEIRS, SECOND] {
            assert_eq!(unit(&ctx, s as u32).tile_7e(&ctx), dest, "state {state:#x}");
        }
        let code = if state == 0xf { 0x13 } else { 0xf };
        assert_eq!(heard, [Some(code), None, None, None], "one sound, from the first unit ordered");
    }
}

#[test]
fn state_f_needs_a_known_mode() {
    let (_b, states, heard) = run(1, 2, |c| order_state_f(c, HUMAN, 2, B));
    assert_eq!((states, heard), ([UNTOUCHED, 0, UNTOUCHED, UNTOUCHED], [None; 4]));
}

#[test]
fn orders_for_own_units_skip_the_others_of_the_list() {
    for (state, dest, code, kind, order) in [
        (5, DEST, 0xf, 1, (|c| order_state_5(c, HUMAN, DEST)) as fn(&mut Ctx)),
        (5, DEST + 0x100, 0xf, 1, |c| order_state_5_below(c, HUMAN, DEST)),
        (0x10, DEST, 0xf, 1, |c| order_state_10(c, HUMAN, DEST)),
        (0x17, HOUSE, 0x1c, 1, |c| order_theft(c, HUMAN, B, 2)),
        (0x17, HOUSE, 0x1b, 1, |c| order_theft(c, HUMAN, B, 3)),
    ] {
        let (mut b, states, heard) = run(kind, 2, order);
        let ctx = b.ctx();
        assert_eq!(states, [state, 0, UNTOUCHED, state]);
        assert_eq!(unit(&ctx, MINE as u32).tile_7e(&ctx), dest);
        assert_eq!(unit(&ctx, SECOND as u32).tile_7e(&ctx), dest);
        assert_eq!(heard, [Some(code), None, None, None]);
    }
}

#[test]
fn only_workers_of_type_seven_are_told_to_build() {
    let (mut b, states, heard) = run(7, 2, |c| {
        unit(c, SECOND as u32).set_kind(c, 1);
        order_build(c, HUMAN, 9, DEST);
    });
    let ctx = b.ctx();
    assert_eq!(states, [0xb, 0, UNTOUCHED, UNTOUCHED]);
    assert_eq!((unit(&ctx, MINE as u32).site_kind(&ctx), unit(&ctx, MINE as u32).tile_7e(&ctx)), (9, DEST));
    assert_eq!(heard, [Some(0x11), None, None, None]);
}

#[test]
fn attack_orders_stamp_the_tick() {
    let (mut b, states, heard) = run(1, 2, |c| {
        TICK_COUNTER.set(c, 1234);
        put(c, 5, OTHER, 0, DEST);
        order_attack(c, HUMAN, 1, 5);
    });
    let ctx = b.ctx();
    assert_eq!(states, [1, 0, UNTOUCHED, 1]);
    let stamps = [MINE, DEAD, THEIRS, SECOND].map(|s| unit(&ctx, s as u32).attack_tick(&ctx));
    assert_eq!(stamps, [1234, 0, 0, 1234]);
    assert_eq!(unit(&ctx, MINE as u32).target(&ctx), 5);
    assert_eq!(heard, [Some(0x17), None, None, None]);
}

#[test]
fn moving_stamps_the_tick_and_stays_silent_for_carriers() {
    for (kind, voice) in [(1u8, Some(0xb)), (0xb, None), (0xf, None), (0x10, None), (0x11, None), (0x12, Some(0xb))] {
        let (mut b, states, heard) = run(kind, 2, |c| {
            TICK_COUNTER.set(c, 55);
            order_send_to(c, HUMAN, DEST);
        });
        let ctx = b.ctx();
        assert_eq!(states, [2, 0, UNTOUCHED, 2], "type {kind:#x}");
        assert_eq!(unit(&ctx, MINE as u32).tile_7e(&ctx), DEST);
        assert_eq!(unit(&ctx, MINE as u32).attack_tick(&ctx), 55);
        assert_eq!(unit(&ctx, THEIRS as u32).attack_tick(&ctx), 0);
        assert_eq!(heard, [voice, None, None, None], "type {kind:#x}");
    }
}

#[test]
fn the_sound_of_a_move_comes_from_the_first_unit_that_has_one() {
    let (_b, _, heard) = run(1, 2, |c| {
        unit(c, MINE as u32).set_kind(c, 0xb);
        order_send_to(c, HUMAN, DEST);
    });
    assert_eq!(heard, [None, None, None, Some(0xb)]);
}

#[test]
fn entering_a_building_sounds_by_building_and_unit_type() {
    for (building, kind, voice) in [
        (1u8, 1u8, Some(0xe)),
        (0xa, 1, Some(0xe)),
        (0xd, 1, Some(0xe)),
        (2, 1, Some(0xa)),
        (2, 0xa, None),
        (0x10, 9, Some(0x19)),
        (0x10, 0xa, Some(0x24)),
        (0x10, 1, None),
        (4, 1, None),
    ] {
        let (mut b, states, heard) = run(kind, building, |c| order_enter_building(c, HUMAN, B));
        let ctx = b.ctx();
        assert_eq!(states, [0xd, 0, 0xd, 0xd], "building {building:#x} type {kind:#x}");
        assert_eq!(unit(&ctx, THEIRS as u32).order_target(&ctx), B);
        assert_eq!(heard, [voice, None, None, None], "building {building:#x} type {kind:#x}");
    }
}

#[test]
fn state_13_is_silent_for_type_nine() {
    for (kind, voice) in [(1u8, Some(0xe)), (9, None)] {
        let (mut b, states, heard) = run(kind, 2, |c| {
            put(c, 5, OTHER, 0, DEST);
            order_state_13(c, HUMAN, 5);
        });
        let ctx = b.ctx();
        assert_eq!(states, [0xd, 0, UNTOUCHED, 0xd]);
        assert_eq!(unit(&ctx, MINE as u32).target(&ctx), 5);
        assert_eq!(heard, [voice, None, None, None]);
    }
}

#[test]
fn only_the_clan_being_played_is_heard() {
    for order in [(|c| order_state_12(c, HUMAN, DEST)) as fn(&mut Ctx), |c| order_send_to(c, HUMAN, DEST)] {
        let (_b, _, heard) = run(1, 2, |c| {
            LIST_OWNER.set(c, OTHER);
            order(c);
        });
        assert_eq!(heard, [None; 4]);
    }
}

#[test]
fn frames_step_every_delay_ticks_and_wrap() {
    let mut b = town();
    let mut ctx = b.ctx();
    let u = put(&mut ctx, MINE, HUMAN, 2, HERE);
    u.set_frame_delay(&mut ctx, 2);
    u.set_frames(&mut ctx, 3);
    let seen: Vec<_> = (0..7)
        .map(|_| {
            tick_frame(&mut ctx, MINE);
            (u.frame(&ctx), u.frame_ticks(&ctx))
        })
        .collect();
    assert_eq!(seen, [(0, 1), (1, 0), (1, 1), (2, 0), (2, 1), (0, 0), (0, 1)]);
    for kind in [0x10u8, 0x1a, 0xff] {
        u.set_kind(&mut ctx, kind);
        tick_frame(&mut ctx, MINE);
        assert_eq!(u.frame_ticks(&ctx), 1, "type {kind:#x}");
    }
}

#[test]
fn type_eleven_hex_drifts_its_mood_instead() {
    let mut b = town();
    let mut ctx = b.ctx();
    let u = put(&mut ctx, MINE, HUMAN, 0x11, HERE);
    u.set_byte_ae(&mut ctx, 1);
    u.set_mode(&mut ctx, 0x20);
    tick_frame(&mut ctx, MINE);
    assert_eq!((u.frame(&ctx), u.frame_ticks(&ctx)), (1, 0));
}

/// The path the movie opened last, up to the NUL.
fn movie_path(ctx: &Ctx) -> Vec<u8> {
    (0..64).map(|i| ctx.rd8(0x4e1b18 + i)).take_while(|&c| c != 0).collect()
}

#[test]
fn a_message_of_kind_ten_opens_its_movie() {
    for (kind, opened) in [(0xa, true), (9, false)] {
        let mut b = town();
        let mut ctx = b.ctx();
        MSG_READ.set(&mut ctx, 2);
        let m = Message::at(2);
        m.set_kind(&mut ctx, kind);
        ctx.wr_bytes(m.addr + EVENT_TEXT_OFFSET, b"intro\0");
        message_movie(&mut ctx);
        assert_eq!(movie_path(&ctx).windows(5).any(|w| w == b"intro"), opened);
    }
}

#[test]
fn toggling_an_ally_adds_then_removes_and_only_the_player_sees_a_movie() {
    for (clan, network, movie) in [(HUMAN, false, true), (HUMAN, true, false), (OTHER, false, false)] {
        let mut b = town();
        b.deselect_by_command = network;
        let mut ctx = b.ctx();
        ctx.wr_bytes(0x509594, b"Q:\0");
        toggle_ally(&mut ctx, clan, AI);
        assert!(crate::diplomacy::allied(&mut ctx, clan, AI));
        assert_eq!(movie_path(&ctx).starts_with(b"Q:"), movie, "clan {clan} network {network}");
        ctx.wr_bytes(0x4e1b18, b"\0");
        toggle_ally(&mut ctx, clan, AI);
        assert!(!crate::diplomacy::allied(&mut ctx, clan, AI));
        assert_eq!(movie_path(&ctx), b"", "removing shows none");
    }
}

/// A unit for [`collect_list`]: owned by `owner`, in the group `tag`.
fn tagged(ctx: &mut Ctx, slot: u16, owner: u8, kind: u8, tag: u8) -> Unit {
    let u = put(ctx, slot, owner, kind, HERE + slot);
    u.set_filter_byte(ctx, tag);
    u
}

#[test]
fn collecting_a_group_lists_the_tagged_live_units_of_the_clan() {
    let mut b = town();
    let mut ctx = b.ctx();
    sounds(&mut ctx, &[1], &[8, 0x16]);
    let a = tagged(&mut ctx, 1, HUMAN, 1, 2);
    let other_tag = tagged(&mut ctx, 2, HUMAN, 1, 3);
    let joined = tagged(&mut ctx, 3, HUMAN, 1, 2);
    joined.set_state(&mut ctx, 0xe);
    let theirs = tagged(&mut ctx, 4, OTHER, 1, 2);
    let dead = tagged(&mut ctx, 5, HUMAN, 1, 2);
    dead.set_state(&mut ctx, 0);
    let second = tagged(&mut ctx, 6, HUMAN, 1, 2);
    set_list(&mut ctx, HUMAN, &[2]);
    other_tag.set_list_flag(&mut ctx, 1);
    collect_list(&mut ctx, HUMAN, 2);
    assert_eq!(listed(&ctx, HUMAN), [1, 6], "the unit of another group is taken out of the list");
    assert_eq!([a, other_tag, joined, theirs, second].map(|u| u.list_flag(&ctx)), [1, 0, 0, 0, 1]);
    assert_eq!(sound_of(&ctx, a).map(|s| s.0), Some(8 << 8));
    assert_eq!(sound_of(&ctx, second), None, "only the first is heard");
}

#[test]
fn a_listed_group_stops_at_255_units() {
    let mut b = town();
    let mut ctx = b.ctx();
    for slot in 0..257 {
        tagged(&mut ctx, slot, HUMAN, 0xa, 2);
    }
    set_list(&mut ctx, HUMAN, &[]);
    collect_list(&mut ctx, HUMAN, 2);
    assert_eq!(listed(&ctx, HUMAN).len(), 255);
    assert_eq!(unit(&ctx, 255).list_flag(&ctx), 0);
}

#[test]
fn a_collected_group_is_heard_through_its_first_unit_that_speaks() {
    for (kind, state, voice) in [(1u8, 7u8, 8), (7, 7, 8), (7, 0xb, 0x16), (7, 0xf, 0x16), (0x11, 7, 8)] {
        let mut b = town();
        let mut ctx = b.ctx();
        // Types 0xa and 0xb-0x10 are silent.
        for (slot, k) in [(1, 0xa), (2, 0xb), (3, 0x10)] {
            tagged(&mut ctx, slot, HUMAN, k, 2);
        }
        let u = tagged(&mut ctx, 4, HUMAN, kind, 2);
        u.set_state(&mut ctx, state);
        sounds(&mut ctx, &[kind, 0xa, 0xb, 0x10], &[8, 0x16]);
        set_list(&mut ctx, HUMAN, &[]);
        if state != 7 {
            play(&mut ctx, u, 0x100);
        }
        collect_list(&mut ctx, HUMAN, 2);
        assert_eq!(sound_of(&ctx, u).map(|s| s.0), Some(voice << 8), "type {kind:#x} state {state:#x}");
        for slot in 1..4 {
            assert_eq!(sound_of(&ctx, unit(&ctx, slot)), None);
        }
    }
    // Not the clan being played.
    let mut b = town();
    let mut ctx = b.ctx();
    sounds(&mut ctx, &[1], &[8]);
    let u = tagged(&mut ctx, 1, OTHER, 1, 2);
    set_list(&mut ctx, OTHER, &[]);
    collect_list(&mut ctx, OTHER, 2);
    assert_eq!((listed(&ctx, OTHER), sound_of(&ctx, u)), (vec![1], None));
}
