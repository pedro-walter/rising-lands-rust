//! Tests of [`super::scan`], on the synthetic map of [`crate::units::test_world`].

use super::scan::*;
use super::walk_tests::{entries, listed};
use crate::layout::buildings::Building;
use crate::layout::units::unit;
use crate::port::Ctx;
use crate::units::test_world::world;

/// List 0 holds units of these types, in slots 1.., the ones in `dead` in state 0.
fn kinds(ctx: &mut Ctx, kinds: &[u8], dead: &[u16]) {
    let units: Vec<_> = (1..).zip(kinds).map(|(s, &k)| (s, 0, k)).collect();
    listed(ctx, 0, &units);
    for &s in dead {
        unit(ctx, s as u32).set_state(ctx, 0);
    }
}

#[test]
fn any_changed_counts_the_whole_list() {
    let mut b = world();
    let c = &mut b.ctx();
    kinds(c, &[1, 1, 1], &[3]);
    assert_eq!(any_changed(c, 0), 0);
    for s in [1, 3] {
        unit(c, s).set_health(c, 1);
    }
    assert_eq!(any_changed(c, 0), 1);
    // The high byte of the count stays above the answer.
    let many = [1u16; 0x101];
    entries(c, 0, &many);
    assert_eq!(any_changed(c, 0), 0x101);
}

#[test]
fn units_must_fit_the_building() {
    let mut b = world();
    let c = &mut b.ctx();
    let clan_bits = 1 << 9;
    for (building_kind, list, want) in
        [(3, &[5u8, 6, 7, 0xd][..], 1), (3, &[5, 8], 0), (4, &[5, 5], 1), (4, &[6], 0), (2, &[5], 0), (3, &[], 0)]
    {
        Building::at(2).set_kind(c, building_kind);
        let units: Vec<_> = (1..).zip(list).map(|(s, &k)| (s, 1, k)).collect();
        listed(c, 1, &units);
        let got = all_fit_building(c, 1, 2);
        let expect = if want == 0 && !list.is_empty() { 0 } else { clan_bits | want };
        assert_eq!(got, expect, "building {building_kind} {list:?}");
    }
    // Dead units are passed over, and any other building type takes an empty list.
    Building::at(2).set_kind(c, 9);
    listed(c, 1, &[(1, 1, 5)]);
    unit(c, 1).set_state(c, 0);
    assert_eq!(all_fit_building(c, 1, 2), clan_bits);
}

#[test]
fn class_a_units_are_checked_by_mode() {
    let mut b = world();
    let c = &mut b.ctx();
    crate::units::test_world::put(c, 40, 0, 0x11, 0);
    crate::units::test_world::put(c, 41, 0, 1, 0);
    kinds(c, &[1, 2], &[]);
    assert_eq!(check_class_a(c, 0, 0, 40), 1, "mode 0 looks at no other unit");
    assert_eq!(check_class_a(c, 0, 1, 40), 0, "unit of type 0x11");
    kinds(c, &[1, 4], &[2]);
    assert_eq!(check_class_a(c, 0, 0, 41), 1, "a dead unit of another class does not count");
    kinds(c, &[1, 4], &[]);
    assert_eq!(check_class_a(c, 0, 0, 41), 0);
    // Types 0xe and 0x10 need a byte at +0xda.
    kinds(c, &[0x10], &[]);
    assert_eq!(check_class_a(c, 0, 0, 41), 0);
    unit(c, 1).set_byte_da(c, 1);
    assert_eq!(check_class_a(c, 0, 0, 41), 1);
}

#[test]
fn mode_1_needs_a_type_compatible_with_the_unit() {
    let mut b = world();
    let c = &mut b.ctx();
    // Type 0x10 allows types 2 and 8 only.
    crate::units::test_world::put(c, 41, 0, 0x10, 0);
    let mut answers = [false; 2];
    for k in [0u8, 1, 2, 3, 8, 0xb, 0xc, 0xf, 0x12, 0x13, 0x14, 0x18, 0x19] {
        kinds(c, &[k], &[]);
        unit(c, 1).set_byte_da(c, 1);
        let compatible = crate::units::state::type_compat_reg(c, k as u32, 0x10) as u8;
        assert_eq!(check_class_a(c, 0, 1, 41), (compatible != 0) as u8, "type {k:#x}");
        assert_eq!(check_class_a(c, 0, 0, 41), 1, "mode 0 does not ask, type {k:#x}");
        answers[(compatible != 0) as usize] = true;
    }
    assert_eq!(answers, [true; 2], "both answers were seen");
}

#[test]
fn all_of_a_kind_reports_the_registers_of_the_scan() {
    let mut b = world();
    let c = &mut b.ctx();
    entries(c, 0, &[]);
    assert_eq!(all_of_kind(c, 0xabcd_0000, 5), 0xabcd_0000);
    kinds(c, &[5, 5], &[]);
    assert_eq!(all_of_kind(c, 0, 5), (2 * 0x114) & !0xff | 1);
    kinds(c, &[5, 6], &[]);
    assert_eq!(all_of_kind(c, 0, 5), (2 * 0x114) & !0xff);
    kinds(c, &[5, 6], &[2]);
    assert_eq!(all_of_kind(c, 0xabcd_0000, 5), 1);
}

#[test]
fn units_fit_a_mode_by_type() {
    let mut b = world();
    let c = &mut b.ctx();
    let table = unit(c, 0).address(c) & !0xff;
    for (mode, list, fit) in [
        (0, &[6u8, 6][..], 1),
        (0, &[6, 5], 0),
        (1, &[5, 0xd], 1),
        (1, &[5, 6], 0),
        (2, &[7], 1),
        (2, &[7, 5], 0),
        (3, &[7], 0),
    ] {
        kinds(c, list, &[]);
        assert_eq!(mode_fit(c, 0, mode), fit, "mode {mode} {list:?}");
        if mode < 3 {
            assert_eq!(mode_fit_reg(c, 0, mode), table | fit as u32);
        }
    }
    assert_eq!(mode_fit_reg(c, 0, 3), 0, "another mode counts no unit");
    kinds(c, &[6], &[1]);
    assert_eq!(mode_fit_reg(c, 0xabcd_0000, 0), 0);
    entries(c, 0, &[]);
    assert_eq!(mode_fit_reg(c, 0xabcd_0000, 0), 0xabcd_0000);
}

#[test]
fn types_0x10_and_0x11_are_looked_for_among_the_active() {
    let mut b = world();
    let c = &mut b.ctx();
    entries(c, 0, &[]);
    assert_eq!(none_of_10_11(c, 0xabcd_0000), 0xabcd_0001);
    for (list, dead, want) in
        [(&[1u8, 2][..], &[][..], 1), (&[1, 0x10], &[], 0), (&[1, 0x11], &[], 0), (&[1, 0x11], &[2], 1)]
    {
        kinds(c, list, dead);
        assert_eq!(none_of_10_11(c, 0xabcd_0000), want, "{list:?}");
    }
}

#[test]
fn class_b_and_class_0b_11_want_every_active_unit_to_fit() {
    let mut b = world();
    let c = &mut b.ctx();
    type Scan = fn(&mut Ctx, u32) -> u32;
    let scans: [(Scan, u8, u8); 2] = [(all_class_b, 1, 3), (all_class_0b_11, 0xc, 1)];
    for (scan, good, bad) in scans {
        entries(c, 0, &[]);
        assert_eq!(scan(c, 0xabcd_0000), 0xabcd_0000);
        kinds(c, &[good, good], &[]);
        assert_eq!(scan(c, 0) as u8, 1);
        kinds(c, &[good, bad], &[]);
        assert_eq!(scan(c, 0) as u8, 0);
        kinds(c, &[good, bad], &[2]);
        assert_eq!(scan(c, 0), 1, "a dead unit of the wrong type is passed over");
        kinds(c, &[good], &[1]);
        assert_eq!(scan(c, 0xabcd_0000), 0, "no active unit");
    }
}

#[test]
fn a_flag_bit_of_an_active_unit_answers() {
    let mut b = world();
    let c = &mut b.ctx();
    entries(c, 0, &[]);
    assert_eq!(any_flag_dc_bit2(c, 0xabcd_0000), 0xabcd_0000);
    kinds(c, &[1, 1], &[]);
    assert_eq!(any_flag_dc_bit2(c, 0xabcd_0000), 0);
    unit(c, 2).set_flags_dc(c, 0xfb);
    assert_eq!(any_flag_dc_bit2(c, 0), 0, "another bit");
    unit(c, 2).set_flags_dc(c, 4);
    assert_eq!(any_flag_dc_bit2(c, 0), 1);
    unit(c, 2).set_state(c, 4);
    assert_eq!(any_flag_dc_bit2(c, 0), 0);
}

#[test]
fn the_types_5_6_7_and_0xd() {
    let mut b = world();
    let c = &mut b.ctx();
    entries(c, 0, &[]);
    assert_eq!(all_of_5_6_7_0d(c, 0xabcd_0000), 0xabcd_0001);
    kinds(c, &[5, 6, 7, 0xd], &[]);
    assert_eq!(all_of_5_6_7_0d(c, 0xabcd_0000), 1);
    kinds(c, &[5, 8], &[]);
    assert_eq!(all_of_5_6_7_0d(c, 0), 0);
    kinds(c, &[5, 8], &[2]);
    assert_eq!(all_of_5_6_7_0d(c, 0), 1);
}
