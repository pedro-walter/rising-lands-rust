//! Tests of [`super::hit`] (the damage of a hit) and [`super::strike`] (what follows from it).

use super::footprint::occupy;
use super::hit::apply_hit;
use super::strike::strike;
use super::test_world::*;
use crate::ai::tasks;
use crate::layout::TICK_COUNTER;
use crate::layout::buildings::{Building, TYPE_10_TABLE, TYPE_10_VALUE, TYPE_11_TABLE, TYPE_11_VALUE};
use crate::layout::map::TILE_OCCUPANT_PTR;
use crate::layout::players::{clan_entry, player};
use crate::layout::sound::Channel;
use crate::layout::units::*;
use crate::layout::video::{FOCUS_TICK, FOCUS_TILE};
use crate::port::{Ctx, Mem};

const ATTACKER: u16 = 1;
const VICTIM: u16 = 2;
const HERE: u16 = 0x1010;
const THERE: u16 = 0x1012;
const HOUSE: u16 = 3;
const TURRET: u16 = 4;

const SOLDIER: u8 = 0;
/// The type that goes up in an effect of its own.
const FIREKEEPER: u8 = 1;
const TRUCK: u8 = 0xb;
const ENVOY: u8 = 0xa;
const TANK: u8 = 0xc;
const FLYER: u8 = 0x10;
const AGENT: u8 = 0x11;

/// The kinds of hits.
const BY_UNIT: u8 = 1;
const BY_BUILDING: u8 = 3;
const BY_WEAPON: u8 = 4;
const BY_MINE: u8 = 8;
const BY_HALF: u8 = 9;

/// The buildings that shoot.
const CATAPULT_TOWER: u8 = 0xa;
const CANNON_TOWER: u8 = 0xb;

/// How far the health of the victim is from its end in these tests.
const HEALTH: u16 = 100;

/// An attacker of the other clan and a victim of the player's, two tiles to its right.
fn pair(ctx: &mut Ctx, attacker: u8, victim: u8) -> (Unit, Unit) {
    let a = put(ctx, ATTACKER, OTHER, attacker, HERE);
    let v = put(ctx, VICTIM, HUMAN, victim, THERE);
    a.set_word_9a(ctx, HEALTH);
    v.set_word_9a(ctx, HEALTH);
    (a, v)
}

/// What a hit of kind `event` with `weapon` takes off the victim of [`pair`].
fn taken(ctx: &mut Ctx, event: u8, weapon: u8) -> u16 {
    let v = unit(ctx, VICTIM as u32);
    v.set_word_9a(ctx, HEALTH);
    apply_hit(ctx, VICTIM, event, ATTACKER, weapon);
    HEALTH.wrapping_sub(v.word_9a(ctx))
}

// The damage.

#[test]
fn the_damage_of_a_unit_adds_its_bonuses_and_takes_off_the_victims() {
    let mut b = battlefield();
    let mut ctx = b.ctx();
    let (a, v) = pair(&mut ctx, SOLDIER, TRUCK);
    set_damage(&mut ctx, SOLDIER, TRUCK, 20);
    // The other way round is not asked for.
    set_damage(&mut ctx, TRUCK, SOLDIER, 60);
    assert_eq!(taken(&mut ctx, BY_UNIT, 0), 20);
    a.set_damage_bonus(&mut ctx, 5);
    assert_eq!(taken(&mut ctx, BY_UNIT, 0), 25);
    // The clan's research for the attacker's type; that of the victim's clan or type is not asked.
    clan_entry(OTHER as u32, SOLDIER as u32).set_w8(&mut ctx, 7);
    clan_entry(HUMAN as u32, SOLDIER as u32).set_w8(&mut ctx, 40);
    clan_entry(OTHER as u32, TRUCK as u32).set_w8(&mut ctx, 40);
    assert_eq!(taken(&mut ctx, BY_UNIT, 0), 32);
    v.set_armour_bonus(&mut ctx, 3);
    assert_eq!(taken(&mut ctx, BY_UNIT, 0), 29);
    // Field 6 of the table comes off too, but it is the attacker's own.
    clan_entry(OTHER as u32, SOLDIER as u32).set_ba(&mut ctx, 4);
    clan_entry(HUMAN as u32, TRUCK as u32).set_ba(&mut ctx, 40);
    assert_eq!(taken(&mut ctx, BY_UNIT, 0), 25);
    // A protected unit loses one less.
    v.set_flags_dc(&mut ctx, 1 << 3);
    assert_eq!(taken(&mut ctx, BY_UNIT, 0), 24);
    v.set_flags_dc(&mut ctx, !(1 << 3));
    assert_eq!(taken(&mut ctx, BY_UNIT, 0), 25);
}

#[test]
fn c01_the_armour_of_the_unit_types_is_ignored() {
    let mut b = battlefield();
    let mut ctx = b.ctx();
    pair(&mut ctx, SOLDIER, TRUCK);
    set_damage(&mut ctx, SOLDIER, TRUCK, 20);
    set_damage(&mut ctx, BY_MINES, TRUCK, 30);
    TYPE_10_TABLE.set(&mut ctx, TRUCK as u32, 40);
    DAMAGE_WEAPON_1D.set(&mut ctx, 80);
    for armour in [0, 1, 10, 0xff] {
        for kind in [SOLDIER, TRUCK] {
            UnitStats::at(kind as u32).set_armour(&mut ctx, armour);
        }
        assert_eq!(taken(&mut ctx, BY_UNIT, 0), 20, "armour {armour}");
        assert_eq!(taken(&mut ctx, BY_MINE, 0), 30, "armour {armour}");
        assert_eq!(taken(&mut ctx, BY_WEAPON, 0x1d), 20, "armour {armour}");
    }
}

#[test]
fn c02_captain_bonus_applies_to_any_unit_nearby() {
    let mut b = battlefield();
    let mut ctx = b.ctx();
    CAPTAIN_BONUS.set(&mut ctx, 2);
    pair(&mut ctx, SOLDIER, TRUCK);
    set_damage(&mut ctx, SOLDIER, TRUCK, 20);
    assert_eq!(taken(&mut ctx, BY_UNIT, 0), 20, "nobody is marked on the map");
    // The attacker itself is enough.
    occupy(&mut ctx, ATTACKER as u32, HERE as u32, 0, 0, 0, 0, 0);
    assert_eq!(taken(&mut ctx, BY_UNIT, 0), 22);
    // One of its clan, whatever its type, up to ten tiles from the attacker, in a circle.
    for (tile, owner, bonus) in [
        (HERE + 10, OTHER, 2),
        (HERE + 11, OTHER, 0),
        (HERE - 10 * 0x100, OTHER, 2),
        (HERE - 11 * 0x100, OTHER, 0),
        (HERE + 0x808, OTHER, 0),
        (HERE + 0x806, OTHER, 2),
        (HERE + 1, HUMAN, 0),
        (HERE + 1, AI, 0),
    ] {
        for kind in [SOLDIER, 5, TRUCK] {
            let mut b = battlefield();
            let mut ctx = b.ctx();
            CAPTAIN_BONUS.set(&mut ctx, 2);
            pair(&mut ctx, SOLDIER, TRUCK);
            set_damage(&mut ctx, SOLDIER, TRUCK, 20);
            let mate = put(&mut ctx, 5, owner, kind, tile);
            ctx.wr16(TILE_OCCUPANT_PTR.get(&ctx) + tile as u32 * 2, 0x4000 | 5 << 3);
            assert_eq!(taken(&mut ctx, BY_UNIT, 0), 20 + bonus, "type {kind} of {owner} at {tile:#x}");
            assert_eq!(mate.word_9a(&ctx), 0);
        }
    }
}

#[test]
fn a_hit_takes_at_least_one_but_for_an_exact_stop() {
    let mut b = battlefield();
    let mut ctx = b.ctx();
    let (_, v) = pair(&mut ctx, SOLDIER, SOLDIER);
    for (damage, armour, protected, want) in [
        (10, 9, 0, 1),
        (10, 11, 0, 1),
        (10, 40, 0, 1),
        // Only a negative rest counts as too little.
        (10, 10, 0, 0),
        (10, 9, 1, 0),
        (10, 11, 1, 0),
        // Protection on top of an exact stop heals.
        (10, 10, 1, 0u16.wrapping_sub(1)),
        // The damage is a signed byte.
        (0x7f, 40, 0, 0x7f - 40),
        (0x80, 0, 0, 1),
    ] {
        set_damage(&mut ctx, SOLDIER, SOLDIER, damage);
        v.set_armour_bonus(&mut ctx, armour);
        v.set_flags_dc(&mut ctx, protected << 3);
        assert_eq!(taken(&mut ctx, BY_UNIT, 0), want, "{damage} against {armour}, {protected}");
    }
}

#[test]
fn a_building_hits_by_its_type_and_the_victims() {
    let mut b = battlefield();
    let mut ctx = b.ctx();
    let (_, v) = pair(&mut ctx, SOLDIER, TRUCK);
    TYPE_10_TABLE.set(&mut ctx, TRUCK as u32, 11);
    TYPE_10_TABLE.set(&mut ctx, SOLDIER as u32, 12);
    TYPE_11_TABLE.set(&mut ctx, TRUCK as u32, 13);
    // The attacker is a building's number here; unit 4 lends its (no) clan bonus.
    for (kind, victim, want) in [(CATAPULT_TOWER, TRUCK, 11), (CATAPULT_TOWER, SOLDIER, 12), (CANNON_TOWER, TRUCK, 13)]
    {
        Building::at(TURRET as u32).set_kind(&mut ctx, kind);
        v.set_kind(&mut ctx, victim);
        v.set_word_9a(&mut ctx, HEALTH);
        apply_hit(&mut ctx, VICTIM, BY_BUILDING, TURRET, 0);
        assert_eq!(v.word_9a(&ctx), HEALTH - want, "tower {kind:#x} on type {victim:#x}");
    }
}

#[test]
fn a_nova_does_a_quarter_to_vehicles() {
    let mut b = battlefield();
    let mut ctx = b.ctx();
    let (_, v) = pair(&mut ctx, SOLDIER, SOLDIER);
    DAMAGE_WEAPON_1D.set(&mut ctx, 50);
    DAMAGE_WEAPON_1E.set(&mut ctx, 90);
    let mut armoured = vec![];
    for kind in 0..=0x19 {
        v.set_kind(&mut ctx, kind);
        match (taken(&mut ctx, BY_WEAPON, 0x1d), taken(&mut ctx, BY_WEAPON, 0x1e)) {
            (12, 22) => armoured.push(kind),
            other => assert_eq!(other, (50, 90), "type {kind:#x}"),
        }
    }
    assert_eq!(armoured, [3, 0xb, 0xc, 0xd, 0xe, 0xf, 0x10, 0x19]);
}

#[test]
fn a_mine_hits_by_the_victims_type_and_hunger_by_half() {
    let mut b = battlefield();
    let mut ctx = b.ctx();
    let (_, v) = pair(&mut ctx, SOLDIER, TRUCK);
    set_damage(&mut ctx, BY_MINES, TRUCK, 33);
    set_damage(&mut ctx, BY_MINES, SOLDIER, 44);
    set_damage(&mut ctx, SOLDIER, TRUCK, 55);
    assert_eq!(taken(&mut ctx, BY_MINE, 0), 33);
    assert_eq!(taken(&mut ctx, BY_HALF, 0), HEALTH / 2);
    v.set_word_9a(&mut ctx, 1);
    apply_hit(&mut ctx, VICTIM, BY_HALF, ATTACKER, 0);
    assert_eq!((v.word_9a(&ctx), v.state(&ctx)), (0, 4), "the last point goes whole");
}

// What the one hit does.

#[test]
fn the_victim_cries_out_where_the_player_sees_it() {
    let mut b = battlefield();
    let mut ctx = b.ctx();
    let (_, v) = pair(&mut ctx, SOLDIER, TRUCK);
    v.set_tile(&mut ctx, HERE);
    v.set_sound_flag(&mut ctx, 1);
    taken(&mut ctx, BY_UNIT, 0);
    assert_eq!((sound_of(&ctx, v), v.sound_flag(&ctx)), (Some((0x100, 0x32)), 0));
    let (_, v) = pair(&mut ctx, SOLDIER, TRUCK);
    v.set_tile(&mut ctx, HERE);
    hide(&mut ctx, HERE);
    taken(&mut ctx, BY_UNIT, 0);
    assert_eq!(sound_of(&ctx, v), None);
}

#[test]
fn the_ai_hears_of_hits_by_units_and_buildings() {
    let mut b = battlefield();
    let mut ctx = b.ctx();
    for (event, heard, by) in [
        (BY_UNIT, 0x48, Some(ATTACKER)),
        (BY_UNIT, 0x4c, None),
        (BY_BUILDING, 0x4c, Some(ATTACKER)),
        (BY_BUILDING, 0x48, None),
        (BY_WEAPON, 0x48, None),
        (BY_WEAPON, 0x4c, None),
        (BY_MINE, 0x48, None),
    ] {
        let (_, v) = pair(&mut ctx, SOLDIER, SOLDIER);
        v.set_owner(&mut ctx, AI);
        ai_squad(&mut ctx, v, heard);
        taken(&mut ctx, event, 0x1d);
        assert_eq!(v.tile_7e(&ctx), by.unwrap_or(THERE), "event {heard:#x} after a hit of kind {event}");
    }
}

/// The attitudes left by the death of a victim of type `kind` from a hit of kind `event`.
fn death(ctx: &mut Ctx, event: u8, kind: u8) -> Vec<(u8, u8, i16)> {
    for (a, b) in (0..4).flat_map(|a| (0..4).map(move |b| (a, b))) {
        crate::diplomacy::set_attitude(ctx, a, b, 0);
    }
    let (_, v) = pair(ctx, SOLDIER, kind);
    v.set_word_9a(ctx, 20);
    apply_hit(ctx, VICTIM, event, ATTACKER, 0x1d);
    assert_eq!((v.word_9a(ctx), v.state(ctx)), (0, 4), "type {kind:#x}");
    attitudes(ctx)
}

#[test]
fn a_hit_as_large_as_the_health_kills() {
    let mut b = battlefield();
    let mut ctx = b.ctx();
    set_damage(&mut ctx, SOLDIER, SOLDIER, 20);
    let (_, v) = pair(&mut ctx, SOLDIER, SOLDIER);
    v.set_word_9a(&mut ctx, 21);
    apply_hit(&mut ctx, VICTIM, BY_UNIT, ATTACKER, 0);
    assert_eq!((v.word_9a(&ctx), v.state(&ctx)), (1, 7));
    assert_eq!(attitudes(&mut ctx), []);
    assert_eq!(death(&mut ctx, BY_UNIT, SOLDIER), [(HUMAN, OTHER, -1)]);
}

#[test]
fn the_clan_of_a_victim_resents_a_vehicle_more() {
    let mut b = battlefield();
    let mut ctx = b.ctx();
    let mut vehicles = vec![];
    for kind in 0..=0x19 {
        set_damage(&mut ctx, SOLDIER, kind, 20);
        match death(&mut ctx, BY_UNIT, kind)[..] {
            [(HUMAN, OTHER, -2)] => vehicles.push(kind),
            ref other => assert_eq!(other, [(HUMAN, OTHER, -1)], "type {kind:#x}"),
        }
    }
    assert_eq!(vehicles, [3, 0xb, 0xc, 0xd, 0xe, 0xf, 0x10, 0x11]);
    // A building's clan, not that of the unit with the same number.
    let b1 = Building::at(ATTACKER as u32);
    b1.set_owner(&mut ctx, AI);
    b1.set_kind(&mut ctx, CATAPULT_TOWER);
    TYPE_10_TABLE.set(&mut ctx, SOLDIER as u32, 20);
    assert_eq!(death(&mut ctx, BY_BUILDING, SOLDIER), [(HUMAN, AI, -1)]);
    DAMAGE_WEAPON_1D.set(&mut ctx, 20);
    assert_eq!(death(&mut ctx, BY_WEAPON, SOLDIER), [(HUMAN, OTHER, -1)]);
}

#[test]
fn a_firekeeper_dies_in_an_effect() {
    let mut b = battlefield();
    let mut ctx = b.ctx();
    set_damage(&mut ctx, SOLDIER, FIREKEEPER, 20);
    set_damage(&mut ctx, SOLDIER, SOLDIER, 20);
    death(&mut ctx, BY_UNIT, FIREKEEPER);
    assert_eq!(effects_at(&mut ctx), [(6, THERE, (0, 0))]);
    death(&mut ctx, BY_UNIT, SOLDIER);
    assert_eq!(effects_at(&mut ctx), []);
}

#[test]
fn every_kill_promotes_a_unit_on_foot() {
    let mut b = battlefield();
    let mut ctx = b.ctx();
    let mut promoted = vec![];
    for kind in 0..=0x19 {
        set_damage(&mut ctx, kind, SOLDIER, 20);
        let (a, v) = pair(&mut ctx, kind, SOLDIER);
        // Rank 1 with some experience, which is lost.
        a.set_rank_value(&mut ctx, 1 << 5 | 7);
        v.set_word_9a(&mut ctx, 20);
        apply_hit(&mut ctx, VICTIM, BY_UNIT, ATTACKER, 0);
        match a.rank_value(&ctx) {
            0x40 => {
                assert_eq!(a.armour_bonus(&ctx), 1, "what rank 2 brings");
                promoted.push(kind);
            }
            other => assert_eq!(other, 1 << 5 | 7),
        }
    }
    assert_eq!(promoted, [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 0xa, 0x19]);
    // Rank 4 is the last one; other hits do not count.
    DAMAGE_WEAPON_1D.set(&mut ctx, 20);
    for (event, rank, want) in [(BY_UNIT, 4, 4 << 5), (BY_WEAPON, 1, 1 << 5 | 7)] {
        let (a, v) = pair(&mut ctx, SOLDIER, SOLDIER);
        a.set_rank_value(&mut ctx, rank << 5 | 7);
        v.set_word_9a(&mut ctx, 20);
        apply_hit(&mut ctx, VICTIM, event, ATTACKER, 0x1d);
        assert_eq!((v.state(&ctx), a.rank_value(&ctx)), (4, want));
    }
}

// Strikes on buildings.

/// A house of `owner` at [`THERE`], on the map.
fn house(ctx: &mut Ctx, owner: u8) -> Building {
    let h = build(ctx, HOUSE, owner, 8, THERE);
    h.set_alternate_progress(ctx, 0);
    h.set_progress(ctx, 1000);
    ctx.wr32(h.addr + 0x100, NO_SOUND);
    stand(ctx, HOUSE, THERE);
    h
}

#[test]
fn a_strike_damages_the_building_on_the_tile() {
    let mut b = battlefield();
    let mut ctx = b.ctx();
    set_damage(&mut ctx, SOLDIER, TO_BUILDINGS, 30);
    clan_entry(OTHER as u32, SOLDIER as u32).set_w8(&mut ctx, 7);
    DAMAGE_WEAPON_1D.set(&mut ctx, 51);
    DAMAGE_WEAPON_1E.set(&mut ctx, 91);
    TYPE_10_VALUE.set(&mut ctx, 13);
    TYPE_11_VALUE.set(&mut ctx, 14);
    for (kind, weapon, tower, want) in [
        (BY_UNIT, 0x1d, 0, 37),
        (BY_WEAPON, 0x1d, 0, 25),
        (BY_WEAPON, 0x1e, 0, 45),
        (BY_WEAPON, 0, 0, 2),
        (BY_BUILDING, 0, CATAPULT_TOWER, 13),
        (BY_BUILDING, 0, CANNON_TOWER, 14),
        (2, 0, 0, 2),
    ] {
        for (even, effect) in [(true, 0xf), (false, 0x10)] {
            // Someone stands there too, and stays unhurt.
            let (_, v) = pair(&mut ctx, SOLDIER, SOLDIER);
            house(&mut ctx, HUMAN);
            Building::at(ATTACKER as u32).set_kind(&mut ctx, tower);
            next_random(&mut ctx, |r| (r & 1 == 0) == even);
            strike(&mut ctx, THERE, kind, ATTACKER, weapon, 0);
            assert_eq!(building_damage(&ctx, HOUSE), want, "kind {kind} weapon {weapon:#x} tower {tower:#x}");
            assert_eq!(effects(&mut ctx), [(effect, THERE)]);
            assert_eq!(v.word_9a(&ctx), HEALTH);
        }
    }
}

#[test]
fn a_strike_from_above_passes_the_building_by() {
    let mut b = battlefield();
    let mut ctx = b.ctx();
    let (_, v) = pair(&mut ctx, SOLDIER, FLYER);
    v.set_mode(&mut ctx, 0x32);
    set_damage(&mut ctx, SOLDIER, FLYER, 20);
    house(&mut ctx, HUMAN);
    strike(&mut ctx, THERE, BY_UNIT, ATTACKER, 0, 1);
    assert_eq!((building_damage(&ctx, HOUSE), v.word_9a(&ctx)), (0, HEALTH - 20));
    // The flag means the air: who walks there is safe, and without it the flyer is.
    let (_, v) = pair(&mut ctx, SOLDIER, SOLDIER);
    set_damage(&mut ctx, SOLDIER, SOLDIER, 20);
    strike(&mut ctx, THERE, BY_UNIT, ATTACKER, 0, 1);
    assert_eq!(v.word_9a(&ctx), HEALTH);
}

/// Allies on both sides: every clan with every other.
fn all_allied(ctx: &mut Ctx) {
    for clan in 0..4 {
        player(ctx, clan).set_ally_mask(ctx, 0xf & !(1 << clan));
    }
}

fn masks(ctx: &Ctx) -> [u8; 3] {
    [0, 1, 2].map(|c| player(ctx, c).ally_mask(ctx))
}

#[test]
fn an_attack_on_a_building_ends_the_alliance_of_its_clan() {
    let mut b = battlefield();
    let mut ctx = b.ctx();
    pair(&mut ctx, SOLDIER, SOLDIER);
    house(&mut ctx, HUMAN);
    strike(&mut ctx, THERE, BY_UNIT, ATTACKER, 0, 0);
    assert_eq!((attitudes(&mut ctx), hostile_acts(&ctx)), (vec![], vec![(1, 0, 1)]), "no alliance to break");
    all_allied(&mut ctx);
    strike(&mut ctx, THERE, BY_UNIT, ATTACKER, 0, 0);
    assert_eq!(attitudes(&mut ctx), [(HUMAN, OTHER, -12)]);
    assert_eq!(masks(&ctx), [0b1100, 0b1100, 0b1011]);
    assert_eq!(hostile_acts(&ctx), [(1, 0, 2)]);
    // The clan of the building that strikes, not of the unit with its number.
    all_allied(&mut ctx);
    Building::at(ATTACKER as u32).set_owner(&mut ctx, AI);
    strike(&mut ctx, THERE, BY_BUILDING, ATTACKER, 0, 0);
    assert_eq!(attitudes(&mut ctx), [(HUMAN, OTHER, -12), (HUMAN, AI, -12)]);
    assert_eq!(masks(&ctx), [0b1010, 0b1101, 0b1010]);
    assert_eq!(hostile_acts(&ctx), [(1, 0, 2), (2, 0, 1)]);
}

#[test]
fn the_ai_answers_an_attack_on_its_building() {
    let mut b = battlefield();
    let mut ctx = b.ctx();
    pair(&mut ctx, SOLDIER, SOLDIER);
    tasks::init_pool(&mut ctx);
    // The task the answer starts has a script.
    ctx.wr16(tasks::SCRIPT_ENTRY + 0x13 * 2, 1);
    house(&mut ctx, AI);
    let answers = |ctx: &mut Ctx| tasks::find(ctx, AI as u32, 0x13, 1, HOUSE as u32).0 != -1;
    strike(&mut ctx, THERE, BY_WEAPON, ATTACKER, 0x1d, 0);
    assert!(!answers(&mut ctx), "only a unit's blow is answered");
    strike(&mut ctx, THERE, BY_UNIT, ATTACKER, 0, 0);
    assert!(answers(&mut ctx));
}

// Strikes on units.

#[test]
fn a_strike_on_an_empty_tile_does_nothing() {
    let mut b = battlefield();
    let mut ctx = b.ctx();
    let (_, v) = pair(&mut ctx, SOLDIER, SOLDIER);
    set_damage(&mut ctx, SOLDIER, SOLDIER, 20);
    strike(&mut ctx, THERE + 1, BY_UNIT, ATTACKER, 0, 0);
    assert_eq!((v.word_9a(&ctx), effects(&mut ctx), hostile_acts(&ctx)), (HEALTH, vec![], vec![]));
}

/// What the victim did after a blow of the attacker: its state, and where it is going or whom it
/// attacks.
fn reaction(ctx: &mut Ctx, kind: u8) -> (u8, u16) {
    let v = unit(ctx, VICTIM as u32);
    strike(ctx, v.tile(ctx), kind, ATTACKER, 0x1d, 0);
    match v.state(ctx) {
        1 => {
            assert_eq!((v.target_mode(ctx), v.attack_phase(ctx)), (1, 0));
            (1, v.target(ctx))
        }
        s => (s, v.tile_7e(ctx)),
    }
}

/// One step on, away from an attacker at the left of [`THERE`].
const AWAY: (u8, u16) = (2, THERE + 1);
const BACK: (u8, u16) = (1, ATTACKER);
const STAYS: (u8, u16) = (7, THERE);

#[test]
fn soldiers_fight_back_and_the_others_run() {
    let mut b = battlefield();
    let mut ctx = b.ctx();
    let mut fighters = vec![];
    for kind in 0..=0x19 {
        pair(&mut ctx, SOLDIER, kind);
        match reaction(&mut ctx, BY_UNIT) {
            BACK => fighters.push(kind),
            other => assert_eq!(other, AWAY, "type {kind:#x}"),
        }
    }
    assert_eq!(fighters, [0, 1, 2, 3, 8, 0xb, 0xc, 0xf, 0x10, 0x12, 0x13, 0x14, 0x15, 0x16, 0x17, 0x18, 0x19]);
}

#[test]
fn who_cannot_be_fought_is_run_from() {
    let mut b = battlefield();
    let mut ctx = b.ctx();
    // Nobody fights an envoy or an agent, and only types 2 and 8 a flyer.
    for (attacker, victim, want) in [
        (ENVOY, SOLDIER, AWAY),
        (AGENT, SOLDIER, AWAY),
        (ENVOY, 2, AWAY),
        (FLYER, SOLDIER, AWAY),
        (FLYER, 2, BACK),
        (FLYER, 8, BACK),
        (FLYER, 3, AWAY),
        (TANK, SOLDIER, BACK),
    ] {
        pair(&mut ctx, attacker, victim);
        assert_eq!(reaction(&mut ctx, BY_UNIT), want, "type {attacker:#x} strikes {victim:#x}");
    }
    // Nor its own clan.
    let (a, _) = pair(&mut ctx, SOLDIER, SOLDIER);
    a.set_owner(&mut ctx, HUMAN);
    assert_eq!(reaction(&mut ctx, BY_UNIT), AWAY);
    // Nor someone it cannot see: flag 1 of the victim.
    let (_, v) = pair(&mut ctx, SOLDIER, SOLDIER);
    v.set_flags_dc(&mut ctx, 1 << 1);
    assert_eq!(reaction(&mut ctx, BY_UNIT), AWAY);
}

#[test]
fn a_busy_soldier_goes_on_for_250_ticks_after_its_order() {
    let mut b = battlefield();
    let mut ctx = b.ctx();
    TICK_COUNTER.set(&mut ctx, 1000);
    // (controller's clan, state, tick of the order, what it does)
    for (owner, state, ordered, want) in [
        (HUMAN, 7, 1000, BACK),
        (HUMAN, 2, 1000, (2, THERE)),
        (HUMAN, 2, 1000 - 250, (2, THERE)),
        (HUMAN, 2, 1000 - 251, BACK),
        (AI, 7, 1000, BACK),
        (AI, 2, 0, (2, THERE)),
    ] {
        let (_, v) = pair(&mut ctx, SOLDIER, SOLDIER);
        v.set_owner(&mut ctx, owner);
        v.set_squad(&mut ctx, u32::MAX);
        v.set_state(&mut ctx, state);
        v.set_attack_tick(&mut ctx, ordered);
        assert_eq!(reaction(&mut ctx, BY_UNIT), want, "clan {owner} in state {state}, ordered at {ordered}");
    }
}

#[test]
fn a_unit_runs_from_where_the_blow_came() {
    let mut b = battlefield();
    let mut ctx = b.ctx();
    const WORKER: u8 = 5;
    for (dx, dy) in DIRECTIONS {
        let (a, _) = pair(&mut ctx, SOLDIER, WORKER);
        let at = |d: i32| (THERE as i32 + d * (dx + dy * 0x100)) as u16;
        // Where the attacker is going counts, not where it was.
        a.set_tile_7c(&mut ctx, at(-3));
        assert_eq!(reaction(&mut ctx, BY_UNIT), (2, at(1)));
    }
    // From a tower: away from its middle. From a nova: always away from the map's first corner.
    let tower = build(&mut ctx, ATTACKER, OTHER, 8, THERE + 0x400);
    tower.set_tile(&mut ctx, THERE + 0x400);
    pair(&mut ctx, SOLDIER, WORKER);
    assert_eq!(reaction(&mut ctx, BY_BUILDING), (2, THERE - 0x100));
    pair(&mut ctx, SOLDIER, SOLDIER);
    assert_eq!(reaction(&mut ctx, BY_WEAPON), (2, THERE + 0x101));
    // At the edge of the map there is nowhere to go.
    let (a, v) = pair(&mut ctx, SOLDIER, WORKER);
    v.set_tile(&mut ctx, 0x1000);
    v.set_tile_7c(&mut ctx, 0x1000);
    v.set_tile_7e(&mut ctx, 0x1000);
    a.set_tile_7c(&mut ctx, 0x1003);
    assert_eq!(reaction(&mut ctx, BY_UNIT), (7, 0x1000));
    // What belongs to nobody neither runs nor fights, but is hit.
    for kind in [SOLDIER, WORKER] {
        set_damage(&mut ctx, SOLDIER, kind, 20);
        let (_, v) = pair(&mut ctx, SOLDIER, kind);
        v.set_owner(&mut ctx, NOBODY);
        assert_eq!((reaction(&mut ctx, BY_UNIT), v.word_9a(&ctx)), (STAYS, HEALTH - 20));
    }
}

#[test]
fn workers_flee_to_the_nearest_store() {
    let mut b = battlefield();
    let mut ctx = b.ctx();
    const WORKER: u8 = 5;
    set_damage(&mut ctx, SOLDIER, WORKER, 20);
    for state in [5, 0x12] {
        let (_, v) = pair(&mut ctx, SOLDIER, WORKER);
        v.set_state(&mut ctx, state);
        assert_eq!(reaction(&mut ctx, BY_UNIT), (state, THERE), "no store: it works on");
        assert_eq!(v.word_9a(&ctx), HEALTH - 20);
    }
    build(&mut ctx, 6, HUMAN, 3, 0x2020);
    build(&mut ctx, 7, HUMAN, 3, 0x1818);
    build(&mut ctx, 8, OTHER, 3, 0x1114);
    for (state, owner, want) in [(5, HUMAN, (2, 0x1818)), (0x12, HUMAN, (2, 0x1818)), (2, HUMAN, AWAY), (5, AI, AWAY)] {
        let (_, v) = pair(&mut ctx, SOLDIER, WORKER);
        v.set_state(&mut ctx, state);
        v.set_owner(&mut ctx, owner);
        v.set_squad(&mut ctx, u32::MAX);
        assert_eq!(reaction(&mut ctx, BY_UNIT), want, "clan {owner} in state {state:#x}");
        assert_eq!(v.word_9a(&ctx), HEALTH - 20);
    }
}

#[test]
fn a_struck_unit_shows_blood_or_sparks() {
    let mut b = battlefield();
    let mut ctx = b.ctx();
    for kind in 0..=0x19 {
        for even in [true, false] {
            pair(&mut ctx, SOLDIER, kind);
            next_random(&mut ctx, |r| (r & 1 == 0) == even);
            strike(&mut ctx, THERE, BY_UNIT, ATTACKER, 0, 0);
            let sparks = if even { 0xf } else { 0x10 };
            let want = match kind {
                3 | 0x19 => vec![],
                0xb..=0x11 => vec![(sparks, (kind == FLYER) as u8)],
                _ => vec![(0xe, 0)],
            };
            let seen = shots(&mut ctx);
            assert!(seen.iter().all(|s| (s.from, s.to, s.offset) == (THERE, THERE, (0, 0))));
            let seen: Vec<_> = seen.iter().map(|s| (s.kind, s.hit.3)).collect();
            assert_eq!(seen, want, "type {kind:#x}");
        }
    }
}

#[test]
fn an_attack_on_a_unit_ends_the_alliance_with_its_clan() {
    let mut b = battlefield();
    let mut ctx = b.ctx();
    pair(&mut ctx, SOLDIER, SOLDIER);
    strike(&mut ctx, THERE, BY_UNIT, ATTACKER, 0, 0);
    assert_eq!((attitudes(&mut ctx), hostile_acts(&ctx)), (vec![], vec![(1, 0, 1)]));
    for (kind, by, left) in [
        (BY_UNIT, OTHER, [0b1100, 0b1100, 0b1011]),
        (BY_WEAPON, OTHER, [0b1100, 0b1100, 0b1011]),
        (BY_BUILDING, AI, [0b1010, 0b1101, 0b1010]),
        // Nobody is blamed for a mine.
        (BY_MINE, NOBODY, [0b1110, 0b1101, 0b1011]),
    ] {
        let mut b = battlefield();
        let mut ctx = b.ctx();
        pair(&mut ctx, SOLDIER, SOLDIER);
        Building::at(ATTACKER as u32).set_owner(&mut ctx, AI);
        all_allied(&mut ctx);
        strike(&mut ctx, THERE, kind, ATTACKER, 0x1d, 0);
        assert_eq!(masks(&ctx), left, "kind {kind}");
        let blamed = by != NOBODY;
        assert_eq!(attitudes(&mut ctx), if blamed { vec![(HUMAN, by, -12)] } else { vec![] });
        assert_eq!(hostile_acts(&ctx), if blamed { vec![(by as u32, 0, 1)] } else { vec![] });
    }
}

#[test]
fn the_player_is_warned_of_an_attack_every_200_ticks() {
    let mut b = battlefield();
    let mut ctx = b.ctx();
    // (victim's clan, attacker's clan, kind of hit, tick of the last warning, warned)
    for (victim, attacker, kind, last, warned) in [
        (HUMAN, OTHER, BY_UNIT, 1000 - 200, true),
        (HUMAN, OTHER, BY_UNIT, 1000 - 199, false),
        // A warning of the future is one of the game before.
        (HUMAN, OTHER, BY_UNIT, 1001, true),
        (HUMAN, OTHER, BY_UNIT, 1000, false),
        (HUMAN, OTHER, BY_WEAPON, 0, true),
        (HUMAN, OTHER, BY_BUILDING, 0, false),
        (HUMAN, HUMAN, BY_UNIT, 0, false),
        (OTHER, HUMAN, BY_UNIT, 0, false),
    ] {
        let (a, v) = pair(&mut ctx, SOLDIER, SOLDIER);
        a.set_owner(&mut ctx, attacker);
        v.set_owner(&mut ctx, victim);
        // It is on its way: the camera goes there.
        v.set_tile_7c(&mut ctx, THERE + 1);
        TICK_COUNTER.set(&mut ctx, 1000);
        FOCUS_TICK.set(&mut ctx, last);
        FOCUS_TILE.set(&mut ctx, 0);
        ALARM_SOUND.set(&mut ctx, NO_SOUND);
        strike(&mut ctx, THERE, kind, ATTACKER, 0x1d, 0);
        let i = ALARM_SOUND.get(&ctx);
        let what = format!("{victim} by {attacker}, kind {kind}, last {last}");
        if warned {
            assert_eq!((FOCUS_TICK.get(&ctx), FOCUS_TILE.get(&ctx)), (1000, THERE + 1), "{what}");
            let ch = Channel::at(i);
            assert_eq!((ctx.rd32(ch.addr), ch.volume(&ctx)), (0x700, 0x100), "{what}");
        } else {
            assert_eq!((FOCUS_TICK.get(&ctx), FOCUS_TILE.get(&ctx), i), (last, 0, NO_SOUND), "{what}");
        }
    }
}
