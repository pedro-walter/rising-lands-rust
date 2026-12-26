//! Tests of the unit events with sounds ([`super::events`]).

use super::events::*;
use crate::buildings::test_world::*;
use crate::groups::List;
use crate::layout::players::clan_entry;
use crate::layout::sound::BANK_C;
use crate::layout::units::{LIST_OWNER, SELECTED_UNIT, Unit};
use crate::port::{Ctx, Mem};

const HERE: u16 = 0x2020;
const HOLDER: u16 = 1;
const MEMBER: u16 = 2;
const SECOND: u16 = 5;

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

fn heard(ctx: &Ctx, u: Unit) -> Option<u32> {
    sound_of(ctx, u).map(|s| s.0 >> 8)
}

#[test]
fn a_call_sounds_only_where_the_tile_is_seen() {
    for (hidden, code, want) in [(false, 8, Some(8)), (true, 8, None)] {
        let mut b = town();
        let mut ctx = b.ctx();
        sounds(&mut ctx, &[1], &[8, 0x10]);
        let u = put(&mut ctx, MEMBER, HUMAN, 1, HERE);
        if hidden {
            hide(&mut ctx, HERE);
        }
        sound_for_unit(&mut ctx, MEMBER, code, 7);
        assert_eq!(heard(&ctx, u), want);
        assert_eq!(u.sound_flag(&ctx), if hidden { 0 } else { 7 });
    }
}

#[test]
fn code_sixteen_is_always_at_full_volume_and_a_busy_channel_is_left() {
    let mut b = town();
    let mut ctx = b.ctx();
    sounds(&mut ctx, &[1], &[8, 0x10]);
    // Far from the view, which dims the others.
    let u = put(&mut ctx, MEMBER, HUMAN, 1, 0x3c3c);
    sound_for_unit(&mut ctx, MEMBER, 0x10, 0);
    let loud = sound_of(&ctx, u).unwrap();
    assert_eq!(loud, (0x1000, 0x100));
    sound_for_unit(&mut ctx, MEMBER, 8, 1);
    assert_eq!((sound_of(&ctx, u), u.sound_flag(&ctx)), (Some(loud), 1));
}

fn add(ctx: &mut Ctx, holder: Unit, kind: u8, value: u16) {
    crate::groups::add(ctx, List::from_address(holder.load_len_addr()), kind, value);
}

/// A holder of `kind` with a member of `member_kind` inside (state 0xe, off the map).
fn holding(ctx: &mut Ctx, kind: u8, member_kind: u8) -> (Unit, Unit) {
    sounds(ctx, &[kind], &[0x26, 0x27]);
    let h = put(ctx, HOLDER, HUMAN, kind, HERE);
    let m = put(ctx, MEMBER, HUMAN, member_kind, HERE);
    m.set_state(ctx, 0xe);
    m.set_on_map(ctx, 0);
    m.set_dest(ctx, 7);
    m.set_order_target(ctx, 7);
    m.set_target(ctx, 7);
    add(ctx, h, 1, MEMBER);
    (h, m)
}

fn put_out(ctx: &Ctx, m: Unit) -> (u8, u8, u16, u16) {
    (m.state(ctx), m.on_map(ctx), m.order_target(ctx), m.target(ctx))
}

#[test]
fn taking_a_member_out_puts_it_next_to_the_holder() {
    // A follower stays in, so the holder is not released.
    let mut b = town();
    let mut ctx = b.ctx();
    let (h, m) = holding(&mut ctx, 0xb, 1);
    let s = put(&mut ctx, SECOND, HUMAN, 2, HERE);
    add(&mut ctx, h, 1, SECOND);
    SELECTED_UNIT.set(&mut ctx, MEMBER);
    m.set_order_state(&mut ctx, 4);
    m.set_offset_x(&mut ctx, 2);
    m.set_offset_y(&mut ctx, 3);
    group_action(&mut ctx, HOLDER, 1, 1);
    assert_eq!(load(&ctx, h), [(1, SECOND)]);
    assert_eq!(put_out(&ctx, m), (7, 1, NONE, NONE));
    let to = m.tile(&ctx);
    assert_ne!(to, HERE);
    assert_eq!((m.next_tile(&ctx), m.goal(&ctx)), (to, to));
    assert_eq!((m.order_state(&ctx), m.offset_x(&ctx), m.offset_y(&ctx)), (0, 0, 0));
    assert_eq!(SELECTED_UNIT.get(&ctx), NONE);
    assert_eq!(occupant(&ctx, to), Some(MEMBER));
    assert_eq!((h.owner(&ctx), s.state(&ctx)), (HUMAN, 7));
}

#[test]
fn an_idle_or_free_member_keeps_its_state() {
    for state in [0u8, 4] {
        let mut b = town();
        let mut ctx = b.ctx();
        let (_, m) = holding(&mut ctx, 0x12, 1);
        m.set_state(&mut ctx, state);
        group_action(&mut ctx, HOLDER, 1, 1);
        assert_eq!(m.state(&ctx), state);
    }
}

#[test]
fn a_carrier_without_followers_is_left_to_nobody() {
    let mut b = town();
    let mut ctx = b.ctx();
    let (h, _) = holding(&mut ctx, 0xb, 3);
    add(&mut ctx, h, 2, 1);
    teleport_holder(&mut ctx);
    group_action(&mut ctx, HOLDER, 1, 3);
    assert_eq!((h.owner(&ctx), h.on_map(&ctx), h.state(&ctx)), (NOBODY, 1, 2));
    assert_eq!(heard(&ctx, h), Some(0x26));
    assert_eq!(load(&ctx, h), [(2, 1)]);
}

/// Puts the holder on the map as the game does.
fn teleport_holder(ctx: &mut Ctx) {
    crate::units::lifecycle::place_on_map(ctx, HOLDER);
}

#[test]
fn a_hidden_or_foreign_carrier_leaves_quietly() {
    for hidden in [true, false] {
        let mut b = town();
        let mut ctx = b.ctx();
        let (h, m) = holding(&mut ctx, 0xc, 3);
        // A member of nobody does not clear the fog where it is put.
        m.set_owner(&mut ctx, NOBODY);
        teleport_holder(&mut ctx);
        if hidden {
            hide(&mut ctx, HERE);
        } else {
            LIST_OWNER.set(&mut ctx, OTHER);
        }
        group_action(&mut ctx, HOLDER, 1, 3);
        assert_eq!((h.owner(&ctx), heard(&ctx, h)), (NOBODY, None), "hidden {hidden}");
    }
}

#[test]
fn a_type_eleven_hex_and_other_types_are_never_released() {
    for kind in [0x11, 0x12, 2] {
        let mut b = town();
        let mut ctx = b.ctx();
        let (h, _) = holding(&mut ctx, kind, 3);
        group_action(&mut ctx, HOLDER, 1, 3);
        assert_eq!(h.owner(&ctx), HUMAN, "type {kind:#x}");
        assert_eq!(load(&ctx, h), []);
    }
}

#[test]
fn a_member_with_nowhere_to_go_stays_in() {
    let mut b = town();
    let mut ctx = b.ctx();
    let (h, m) = holding(&mut ctx, 2, 1);
    for dy in -6i32..=6 {
        for dx in -6i32..=6 {
            block(&mut ctx, (HERE as i32 + dy * 0x100 + dx) as u16);
        }
    }
    group_action(&mut ctx, HOLDER, 1, 1);
    assert_eq!((load(&ctx, h), m.state(&ctx)), (vec![(1, MEMBER)], 0xe));
}

#[test]
fn mode_two_drops_every_piece_of_the_kind_as_markers() {
    let mut b = town();
    let mut ctx = b.ctx();
    let h = put(&mut ctx, HOLDER, HUMAN, 2, HERE);
    give(&mut ctx, h, 1, 2);
    give(&mut ctx, h, 2, 1);
    group_action(&mut ctx, HOLDER, 2, 1);
    assert_eq!(load(&ctx, h), [(2, 2)]);
    assert_eq!(class(&ctx, HERE), (0x43, 2));
    group_action(&mut ctx, HOLDER, 0, 2);
    assert_eq!(load(&ctx, h), [(2, 2)], "other modes do nothing");
}

/// A carrier of `kind` with no one in it and a unit of `b_owner` next to it.
fn pair(ctx: &mut Ctx, kind: u8, owner: u8, b_owner: u8) -> (Unit, Unit) {
    sounds(ctx, &[kind], &[0x27]);
    let a = put(ctx, HOLDER, owner, kind, HERE);
    let b = put(ctx, MEMBER, b_owner, 1, HERE + 1);
    (a, b)
}

#[test]
fn joining_needs_a_carrier_with_room_of_the_same_clan() {
    let mut b = town();
    let mut ctx = b.ctx();
    let (a, m) = pair(&mut ctx, 2, HUMAN, HUMAN);
    let got = join_leader(&mut ctx, HOLDER, MEMBER);
    assert_eq!(got, m.addr & !0xff, "not a carrier");
    a.set_kind(&mut ctx, 0x12);
    assert_eq!(join_leader(&mut ctx, HOLDER, MEMBER) & 0xff, 0);
    a.set_kind(&mut ctx, 0xb);
    add(&mut ctx, a, 2, 0);
    a.set_list_slots(&mut ctx, 1);
    assert_eq!(join_leader(&mut ctx, HOLDER, MEMBER), 0, "full");
    a.set_list_slots(&mut ctx, 0x104);
    a.set_load_len(&mut ctx, 0x104);
    assert_eq!(join_leader(&mut ctx, HOLDER, MEMBER), 0x100);
    a.set_load_len(&mut ctx, 0);
    a.set_list_slots(&mut ctx, 4);
    a.set_owner(&mut ctx, OTHER);
    assert_eq!(join_leader(&mut ctx, HOLDER, MEMBER), 0, "another clan");
    assert_eq!(m.state(&ctx), 7);
}

#[test]
fn a_unit_joins_its_clans_carrier() {
    let mut b = town();
    let mut ctx = b.ctx();
    let (a, m) = pair(&mut ctx, 0xb, HUMAN, HUMAN);
    add(&mut ctx, a, 2, 1);
    let got = join_leader(&mut ctx, HOLDER, MEMBER);
    assert_eq!(got, (m.addr & !0xff) | 1);
    assert_eq!(a.load_len(&ctx), 2);
    assert_eq!((a.load_kinds(&ctx, 1), a.load_values(&ctx, 1), a.load_count(&ctx)), (1, MEMBER, 2));
    assert_eq!((m.state(&ctx), a.list_slots(&ctx)), (0xe, 4));
    assert_eq!(heard(&ctx, a), None);
}

#[test]
fn an_ownerless_carrier_takes_the_clan_of_the_first_to_join() {
    let mut b = town();
    let mut ctx = b.ctx();
    let (a, _) = pair(&mut ctx, 0xc, NOBODY, HUMAN);
    // Capacity: the type's code (2 for type 0xc) plus the clan's table field.
    clan_entry(HUMAN as u32, 0xc).set_bb(&mut ctx, 5);
    cover_with_fog(&mut ctx, HUMAN);
    assert_eq!(join_leader(&mut ctx, HOLDER, MEMBER) & 0xff, 1);
    assert_eq!((a.owner(&ctx), a.list_slots(&ctx)), (HUMAN, 7));
    assert_eq!(watchers(&ctx, HUMAN, HERE), 1);
    assert_eq!(heard(&ctx, a), Some(0x27));

    // Not for another clan being played.
    let mut b = town();
    let mut ctx = b.ctx();
    let (a, _) = pair(&mut ctx, 0xc, NOBODY, OTHER);
    assert_eq!(join_leader(&mut ctx, HOLDER, MEMBER) & 0xff, 1);
    assert_eq!((a.owner(&ctx), heard(&ctx, a)), (OTHER, None));
}

/// Seeds the generator so that the next three draws meet `want`.
fn draws(ctx: &mut Ctx, want: impl Fn([u32; 3]) -> bool) {
    let seed = (1..)
        .find(|&s| {
            let mut x = s;
            want([0, 1, 2].map(|_| crate::rng::step(&mut x)))
        })
        .unwrap();
    ctx.state_mut().rng.seed = seed;
}

/// A unit of type 0x11 with its mood bytes.
fn moody(ctx: &mut Ctx, level: u8, m94: u8, m95: u8, m96: u8) -> Unit {
    let u = put(ctx, HOLDER, HUMAN, 0x11, HERE);
    u.set_mode(ctx, level);
    u.set_byte_94(ctx, m94);
    u.set_byte_95(ctx, m95);
    u.set_byte_96(ctx, m96);
    u
}

#[test]
fn a_high_level_moves_the_first_mood_byte_around() {
    for (from, third, want) in [(0u8, 0u32, 1u8), (2, 0, 1), (1, 0, 0), (1, 1, 1), (1, 2, 2)] {
        let mut b = town();
        let mut ctx = b.ctx();
        let u = moody(&mut ctx, 0x40, from, 1, 5);
        // The first draw moves the byte, the others do nothing.
        draws(&mut ctx, |[a, b, c]| {
            a % 0x28 == 0 && (if from == 1 { b % 3 == third && c % 10 != 0 } else { b % 10 != 0 && c % 10 != 0 })
        });
        drift_mood(&mut ctx, HOLDER);
        assert_eq!(u.byte_94(&ctx), want, "from {from} draw {third}");
    }
}

#[test]
fn a_low_level_lets_the_first_byte_fall() {
    for (from, want) in [(3u8, 2u8), (0, 0)] {
        let mut b = town();
        let mut ctx = b.ctx();
        let u = moody(&mut ctx, 0x28, from, 1, 5);
        draws(&mut ctx, |[a, b, c]| a % 0x28 == 0 && b % 10 != 0 && c % 10 != 0);
        drift_mood(&mut ctx, HOLDER);
        assert_eq!(u.byte_94(&ctx), want);
    }
}

#[test]
fn the_second_pair_swings_between_zero_and_sixteen() {
    for (level, m95, m96, want) in [
        (0x40, 0, 5, (0, 4)),
        (0x40, 1, 5, (1, 6)),
        (0x40, 0, 0, (0, 1)),
        (0x40, 0, 1, (1, 0)),
        (0x40, 1, 0xe, (0, 0xf)),
        (0x40, 1, 0x10, (1, 0x10)),
        (0x28, 1, 5, (0, 4)),
    ] {
        let mut b = town();
        let mut ctx = b.ctx();
        let u = moody(&mut ctx, level, 1, m95, m96);
        draws(&mut ctx, |[a, b, c]| a % 0x28 != 0 && b % 10 == 0 && c % 10 != 0);
        drift_mood(&mut ctx, HOLDER);
        assert_eq!((u.byte_95(&ctx), u.byte_96(&ctx)), want, "level {level:#x} from {m95} {m96}");
    }
}

#[test]
fn the_level_sinks_one_time_in_ten() {
    for (hit, want) in [(true, 0x3f), (false, 0x40)] {
        let mut b = town();
        let mut ctx = b.ctx();
        let u = moody(&mut ctx, 0x40, 1, 1, 5);
        draws(&mut ctx, |[a, b, c]| a % 0x28 != 0 && b % 10 != 0 && (c % 10 == 0) == hit);
        drift_mood(&mut ctx, HOLDER);
        assert_eq!(u.mode(&ctx), want);
    }
}

#[test]
fn a_quiet_unit_at_the_bottom_sets_the_flag_and_is_heard() {
    for (hidden, sound) in [(false, Some(8)), (true, None)] {
        let mut b = town();
        let mut ctx = b.ctx();
        sounds(&mut ctx, &[0x11], &[8]);
        let u = moody(&mut ctx, 0x27, 0, 1, 0);
        u.set_frame(&mut ctx, 9);
        if hidden {
            hide(&mut ctx, HERE);
        }
        draws(&mut ctx, |[a, b, c]| a % 0x28 != 0 && b % 10 != 0 && c % 10 != 0);
        drift_mood(&mut ctx, HOLDER);
        assert_eq!((u.byte_ae(&ctx), u.frame(&ctx)), (1, 0));
        assert_eq!(heard(&ctx, u), sound);
    }
    // Not while a byte is still moving.
    for (m94, m96) in [(1, 0), (0, 5)] {
        let mut b = town();
        let mut ctx = b.ctx();
        let u = moody(&mut ctx, 0x27, m94, 1, m96);
        draws(&mut ctx, |[a, b, c]| a % 0x28 != 0 && b % 10 != 0 && c % 10 != 0);
        drift_mood(&mut ctx, HOLDER);
        assert_eq!(u.byte_ae(&ctx), 0);
    }
}

#[test]
fn while_flagged_the_level_rises_and_the_frame_counts() {
    for (level, up, want, flag) in [(0x30, true, 0x31, 1), (0x31, true, 0x32, 0), (0x30, false, 0x30, 1)] {
        let mut b = town();
        let mut ctx = b.ctx();
        let u = moody(&mut ctx, level, 1, 1, 5);
        u.set_byte_ae(&mut ctx, 1);
        u.set_frame(&mut ctx, 4);
        draws(&mut ctx, |[a, _, _]| (a % 5 == 0) == up);
        drift_mood(&mut ctx, HOLDER);
        assert_eq!((u.mode(&ctx), u.byte_ae(&ctx), u.frame(&ctx)), (want, flag, 5));
        assert_eq!((u.byte_94(&ctx), u.byte_96(&ctx)), (1, 5), "the other bytes rest");
    }
}

#[test]
fn followers_are_the_plain_types() {
    let counted: Vec<u8> = (0..0x1a).filter(|&k| counts_as_follower(k)).collect();
    assert_eq!(counted, [0, 1, 2, 4, 5, 6, 7, 8, 9, 0xa, 0x12, 0x13, 0x14, 0x15, 0x16, 0x17, 0x18]);
}

#[test]
fn clearing_the_selection_leaves_none_selected() {
    let mut b = town();
    let mut ctx = b.ctx();
    SELECTED_UNIT.set(&mut ctx, 4);
    clear_selection(&mut ctx);
    assert_eq!(SELECTED_UNIT.get(&ctx), NONE);
}
