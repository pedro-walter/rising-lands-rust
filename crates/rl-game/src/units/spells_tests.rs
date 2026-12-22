//! Tests of [`super::spells`]: what each of the five sections of `RISING.INI` does when cast.

use super::spells::cast;
use super::test_world::*;
use crate::layout::sections::IniSection;
use crate::layout::units::*;
use crate::port::Ctx;

const PRIEST: u16 = 1;
const TARGET: u16 = 2;
/// The slots [`super::init::spawn`] gives out next.
const COPY: u16 = 3;
const DRIVER: u16 = 4;
const HERE: u16 = 0x1010;
const THERE: u16 = 0x1313;

const VISION: u8 = 0;
const TIMER_1: u8 = 1;
const COPIES: u8 = 2;
const PROTECTION: u8 = 3;
const NOVA: u8 = 4;

const MANA: u8 = 100;

/// A priest of `owner` and a unit of the other clan; each section has its own cost and duration.
fn scene(ctx: &mut Ctx, owner: u8, kind: u8) -> (Unit, Unit) {
    for k in 0..5 {
        IniSection::at(k).set_mana(ctx, 10 + k as u8);
        IniSection::at(k).set_duration(ctx, 0x300 + k as u16);
    }
    let taken = put(ctx, 0, OTHER, 0, 0x3030);
    assert_eq!(taken.state(ctx), 7, "slot 0 is in use");
    let p = put(ctx, PRIEST, owner, 4, HERE);
    p.set_byte_da(ctx, MANA);
    let t = put(ctx, TARGET, OTHER, kind, THERE);
    t.set_word_9a(ctx, 77);
    (p, t)
}

fn flash(kind: u8, tile: u16) -> Shot {
    Shot { kind, from: tile, to: tile, offset: (0, 0), hit: (0, 0, 0, 0) }
}

#[test]
fn vision_opens_a_disc_of_sight_on_a_tile() {
    let mut b = battlefield();
    let mut ctx = b.ctx();
    let (p, _) = scene(&mut ctx, HUMAN, 0);
    IniSection::at(VISION as u32).set_radius(&mut ctx, 3);
    cast(&mut ctx, PRIEST, VISION, 0x2020);
    assert_eq!(shots(&mut ctx), [flash(0x1c, 0x2020)]);
    assert_eq!([0x2020, 0x2023, 0x2024].map(|t| watchers(&ctx, HUMAN, t)), [1, 1, 0]);
    assert_eq!(p.byte_da(&ctx), MANA - 10);
    assert_eq!(sound_of(&ctx, p), Some((0x1e00, 0x32)));
}

#[test]
fn timed_spells_start_a_countdown_on_the_target() {
    let mut b = battlefield();
    let mut ctx = b.ctx();
    let (p, t) = scene(&mut ctx, HUMAN, 0);
    // It is on its way to the next tile.
    t.set_tile_7c(&mut ctx, THERE + 1);
    cast(&mut ctx, PRIEST, TIMER_1, TARGET);
    assert_eq!((t.flags_dc(&ctx), t.countdown_e4(&ctx), t.countdown_ec(&ctx)), (1 << 1, 0x301, 0));
    assert_eq!(shots(&mut ctx), [flash(0x1f, THERE + 1)]);
    assert_eq!((p.byte_da(&ctx), sound_of(&ctx, p)), (MANA - 11, Some((0x1f00, 0x32))));

    let (p, t) = scene(&mut ctx, HUMAN, 0);
    t.set_countdown_e4(&mut ctx, 0);
    cast(&mut ctx, PRIEST, PROTECTION, TARGET);
    assert_eq!((t.flags_dc(&ctx), t.countdown_e4(&ctx), t.countdown_ec(&ctx)), (1 << 3, 0, 0x303));
    assert_eq!(shots(&mut ctx), []);
    assert_eq!((p.byte_da(&ctx), sound_of(&ctx, p)), (MANA - 13, Some((0x2100, 0x32))));
}

#[test]
fn a_nova_flies_from_the_priest_to_the_tile() {
    let mut b = battlefield();
    let mut ctx = b.ctx();
    let (p, _) = scene(&mut ctx, HUMAN, 0);
    p.set_tile_7c(&mut ctx, HERE + 1);
    cast(&mut ctx, PRIEST, NOVA, 0x2020);
    let nova = Shot { kind: 0x1d, from: HERE + 1, to: 0x2020, offset: (0, 0), hit: (1, PRIEST, 0, 0) };
    assert_eq!(shots(&mut ctx), [nova]);
    assert_eq!((p.byte_da(&ctx), sound_of(&ctx, p)), (MANA - 14, Some((0x2200, 0x32))));
}

#[test]
fn a_copy_of_the_target_appears_next_to_it_for_a_while() {
    let mut b = battlefield();
    let mut ctx = b.ctx();
    let (p, _) = scene(&mut ctx, HUMAN, 7);
    // The first tile around it is taken.
    block(&mut ctx, THERE - 0x101);
    cast(&mut ctx, PRIEST, COPIES, TARGET);
    let at = THERE - 0xff;
    let c = unit(&ctx, COPY as u32);
    // It serves the clan of the target.
    assert_eq!((c.owner(&ctx), c.kind(&ctx), c.state(&ctx), c.word_9a(&ctx)), (OTHER, 7, 7, 77));
    assert_eq!((c.tile(&ctx), c.on_map(&ctx), occupant(&ctx, at)), (at, 1, Some(COPY)));
    assert_eq!((c.flags_dc(&ctx), c.countdown_e8(&ctx)), (1 << 2, 0x302));
    assert_eq!(unit(&ctx, DRIVER as u32).state(&ctx), 0, "nobody else");
    assert_eq!(shots(&mut ctx), [flash(0x20, at)]);
    assert_eq!((p.byte_da(&ctx), sound_of(&ctx, p)), (MANA - 12, Some((0x2000, 0x32))));
}

#[test]
fn the_copy_of_a_fighting_vehicle_gets_a_driver() {
    for (kind, driven) in [(0xb, true), (0xc, true), (0xf, true), (0xd, false), (0xe, false), (0x10, false)] {
        let mut b = battlefield();
        let mut ctx = b.ctx();
        scene(&mut ctx, HUMAN, kind);
        cast(&mut ctx, PRIEST, COPIES, TARGET);
        let (c, d) = (unit(&ctx, COPY as u32), unit(&ctx, DRIVER as u32));
        assert_eq!((c.kind(&ctx), c.word_9a(&ctx), c.countdown_e8(&ctx)), (kind, 77, 0x302), "type {kind:#x}");
        // A vehicle is made without an owner; its driver brings the clan along.
        let owner = if driven || kind == 0x10 { OTHER } else { NOBODY };
        assert_eq!(c.owner(&ctx), owner, "type {kind:#x}");
        if driven {
            assert_eq!(load(&ctx, c), [(1, DRIVER)], "type {kind:#x}");
            assert_eq!((d.kind(&ctx), d.owner(&ctx), d.state(&ctx), d.on_map(&ctx)), (9, OTHER, 0xe, 0));
            assert_eq!((d.word_9a(&ctx), d.flags_dc(&ctx), d.countdown_e8(&ctx)), (77, 1 << 2, 0x302));
        } else {
            assert_eq!((d.state(&ctx), load(&ctx, c)), (0, vec![]), "type {kind:#x}");
        }
    }
}

#[test]
fn without_room_there_is_no_copy_and_no_cost() {
    let mut b = battlefield();
    let mut ctx = b.ctx();
    let (p, _) = scene(&mut ctx, HUMAN, 0);
    for t in 0..0x4000 {
        block(&mut ctx, t);
    }
    cast(&mut ctx, PRIEST, COPIES, TARGET);
    assert_eq!((unit(&ctx, COPY as u32).state(&ctx), shots(&mut ctx)), (0, vec![]));
    assert_eq!((p.byte_da(&ctx), sound_of(&ctx, p)), (MANA, Some((0x2000, 0x32))), "it was heard, though");
}

#[test]
fn only_the_player_hears_his_priests() {
    let mut b = battlefield();
    let mut ctx = b.ctx();
    for k in 0..5 {
        let (p, _) = scene(&mut ctx, OTHER, 0);
        cast(&mut ctx, PRIEST, k, TARGET);
        assert_eq!((sound_of(&ctx, p), p.byte_da(&ctx)), (None, MANA - 10 - k), "section {k}");
    }
}

#[test]
fn there_is_no_sixth_spell() {
    let mut b = battlefield();
    let mut ctx = b.ctx();
    let (p, t) = scene(&mut ctx, HUMAN, 0);
    IniSection::at(5).set_mana(&mut ctx, 9);
    cast(&mut ctx, PRIEST, 5, TARGET);
    assert_eq!((p.byte_da(&ctx), sound_of(&ctx, p)), (MANA, None));
    assert_eq!((t.flags_dc(&ctx), shots(&mut ctx)), (0, vec![]));
}
