//! Tests of [`super::roster`] and [`super::upkeep`] that need no game data.

use super::roster::*;
use super::upkeep::*;
use crate::layout::buildings::*;
use crate::layout::economy::{FOOD, Storage, stock};
use crate::layout::misc::SELECTION_BYTE;
use crate::layout::units::{UNITS_PTR, Unit};
use crate::port::testing::FlatBackend;
use crate::port::{Ctx, Mem};

const UNITS: u32 = 0x66_0000;

#[test]
fn enabled_types_follow_the_table_and_the_selection() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    BUILDING_TYPE_ENABLED.set(&mut ctx, 22 + 8, 1);
    BUILDING_TYPE_ENABLED.set(&mut ctx, 22 + 5, 1);
    assert_eq!(type_enabled(&mut ctx, 1, 8), 1);
    SELECTION_BYTE.set(&mut ctx, 1);
    assert_eq!((type_enabled(&mut ctx, 1, 8), type_enabled(&mut ctx, 1, 0xc)), (0, 0));
    assert_eq!(type_enabled(&mut ctx, 1, 5), 1);
}

#[test]
fn group_checks_of_a_building() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    let rec = Building::at(3);
    UNITS_PTR.set(&mut ctx, UNITS);
    Unit::from_addr(UNITS).offset(5).set_kind(&mut ctx, 9);
    Building::at(3).set_kind(&mut ctx, 0x15);
    assert_eq!(has_group_unit(&mut ctx, 3) & 0xff, 0);
    // One entry of kind 1 and value 9 in the list at +0xc.
    let list = rec.members();
    list.set_len(&mut ctx, 1);
    list.set_slots(&mut ctx, 1);
    list.set_values(&mut ctx, 0, 5);
    list.set_kinds(&mut ctx, 0, 1);
    assert_eq!(count_group_kind_9(&mut ctx, 3) & 0xffff, 1);
    // A type 9 unit counts as plain; kinds 2 and 4 would also count it as the kind 1 value 9.
    assert_eq!(has_group_unit(&mut ctx, 3) & 0xff, 1);
    Building::at(3).set_kind(&mut ctx, 2);
    assert_eq!(has_group_unit(&mut ctx, 3) & 0xff, 1);
    Building::at(3).set_kind(&mut ctx, 4);
    assert_eq!(has_group_unit(&mut ctx, 3) & 0xff, 1);
    Unit::from_addr(UNITS).offset(5).set_kind(&mut ctx, 3);
    assert_eq!(has_group_unit(&mut ctx, 3) & 0xff, 0);
    Building::at(3).set_kind(&mut ctx, 0x15);
    assert_eq!(has_group_unit(&mut ctx, 3) & 0xff, 0);
}

#[test]
fn demotion_changes_a_type_f_building() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    CLAN_BUILDING.set(&mut ctx, 1, 4);
    Building::at(4).set_kind(&mut ctx, 0x10);
    demote_building(&mut ctx, 1);
    assert_eq!(Building::at(4).kind(&ctx), 0x10);
    Building::at(4).set_kind(&mut ctx, 0xf);
    Building::at(4).set_level_rising(&mut ctx, 1);
    demote_building(&mut ctx, 1);
    let r = Building::at(4);
    assert_eq!((r.kind(&ctx), r.level_rising(&ctx), r.field_80(&ctx)), (0x14, 0, 0x14));
}

#[test]
fn group_lists_are_reset_and_filled() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    let list = |clan: u32, kind: u32| BUILDING_TABLE_4DD6E8 + clan * 0x8f0 + kind * 0x68;
    // A clan above 3 changes nothing.
    ctx.wr16(list(0, 3), 7);
    rebuild_group_list(&mut ctx, 4, 3);
    assert_eq!(ctx.rd16(list(0, 3)), 7);
    // Type 3 only resets (to three slots).
    rebuild_group_list(&mut ctx, 0, 3);
    assert_eq!((ctx.rd16(list(0, 3)), ctx.rd16(list(0, 3) + 2)), (0, 3));
    // The unit types with a set pair flag are added with value 6.
    for kind in [1u8, 2, 5, 0xd, 0x10, 0x12, 0x14, 6] {
        rebuild_group_list(&mut ctx, 1, kind);
        assert!(ctx.rd16(list(1, kind as u32) + 2) > 0, "{kind}");
    }
    // Type 0xf adds the entry for type 0x14 only when enabled.
    rebuild_group_list(&mut ctx, 1, 0xf);
    assert_eq!(ctx.rd16(list(1, 0xf)), 0);
    BUILDING_TYPE_ENABLED.set(&mut ctx, 22 + 0x14, 1);
    rebuild_group_list(&mut ctx, 1, 0xf);
    assert_eq!(ctx.rd16(list(1, 0xf)), 1);
    // Unlisted types are left alone.
    ctx.wr16(list(1, 4), 5);
    rebuild_group_list(&mut ctx, 1, 4);
    assert_eq!(ctx.rd16(list(1, 4)), 5);
}

/// A world where a unit type has the first stat word 40 and clan 1 owns the building 2 whose
/// target is unit 1.
fn world(ctx: &mut Ctx) {
    UNITS_PTR.set(ctx, UNITS);
    let unit = Unit::from_addr(UNITS).offset(1);
    unit.set_kind(ctx, 3);
    unit.set_health(ctx, 50);
    let stats = crate::layout::units::UnitStats::at(3);
    stats.set_cost_potato(ctx, 40);
    stats.set_max_health(ctx, 100);
    let b = Building::at(2);
    b.set_owner(ctx, 1);
    b.set_target2(ctx, 1);
    b.set_training_progress(ctx, 10000);
    stock(1, FOOD).set_amount(ctx, 10);
    stock(1, FOOD).set_theft_floor(ctx, 0);
    let s = Storage::at(1);
    s.set_count(ctx, 2);
    s.set_capacity(ctx, 100);
}

#[test]
fn paying_for_the_target_takes_one_food() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    world(&mut ctx);
    pay_food_for_target(&mut ctx, 2);
    assert_eq!(stock(1, FOOD).amount(&ctx), 9);
    assert_eq!(PAID_WORDS.get(&ctx, 1), 20);
    assert_eq!(Storage::at(1).fill(&ctx), 0);
    // Paid already: nothing more.
    pay_food_for_target(&mut ctx, 2);
    assert_eq!(stock(1, FOOD).amount(&ctx), 9);
    // Broke: the flag is set instead.
    PAID_WORDS.set(&mut ctx, 1, 0);
    stock(1, FOOD).set_amount(&mut ctx, 0);
    pay_food_for_target(&mut ctx, 2);
    assert_eq!(UNAFFORDED_A.get(&ctx, 1), 1);
    assert_eq!(PAID_WORDS.get(&ctx, 1), 0);
}

#[test]
fn paying_for_a_unit_takes_one_food_when_the_product_grows() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    world(&mut ctx);
    // Half the stat word is 20, 20 * 50 / 100 = 10 is added; 20 * 51 / 100 is also 10: no payment.
    pay_food_for_unit(&mut ctx, 2, 1);
    assert_eq!(stock(1, FOOD).amount(&ctx), 10);
    // From 4 the product crosses a multiple of 100 (0 added, 1 after): one food is taken.
    Unit::from_addr(UNITS).offset(1).set_health(&mut ctx, 4);
    pay_food_for_unit(&mut ctx, 2, 1);
    assert_eq!(stock(1, FOOD).amount(&ctx), 9);
    stock(1, FOOD).set_amount(&mut ctx, 0);
    Unit::from_addr(UNITS).offset(1).set_health(&mut ctx, 4);
    pay_food_for_unit(&mut ctx, 2, 1);
    assert_eq!(UNAFFORDED_B.get(&ctx, 1), 1);
}

#[test]
fn the_damage_table_is_read_from_the_ini() {
    let name = "p3014_damage.ini";
    std::fs::write(std::env::temp_dir().join(name), "[PHARE]\nDEGAT=1,2,3\n").unwrap();
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    let put = |ctx: &mut Ctx, at: u32, s: &str| {
        for (i, c) in s.bytes().chain([0]).enumerate() {
            ctx.wr8(at + i as u32, c);
        }
    };
    put(&mut ctx, 0x508f94, name);
    put(&mut ctx, BuildingType::at(4).name(), "PHARE");
    put(&mut ctx, 0x494261, "DEGAT");
    put(&mut ctx, 0x494267, "%d");
    load_damage_table(&mut ctx, 4);
    let t: Vec<u8> = (0..5).map(|i| TYPE_10_TABLE.get(&ctx, i)).collect();
    // The entries that are missing keep the last value read.
    assert_eq!(t, [1, 2, 3, 3, 3]);
    // Type 0xb goes to the other table.
    put(&mut ctx, BuildingType::at(0xb).name(), "PHARE");
    load_damage_table(&mut ctx, 0xb);
    assert_eq!(TYPE_11_TABLE.get(&ctx, 1), 2);
}
