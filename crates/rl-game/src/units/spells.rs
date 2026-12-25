//! A unit casting the effect of an INI section ([`crate::sections`]) on a target (P3-063). The
//! roles of the five sections are inferred from the code and *unverified*.

use super::events::{join_leader, sound_for_unit};
use super::footprint::free_in_rings;
use super::init::spawn;
use super::kinds::{class_0b_0f, class_a};
use super::lifecycle::place_on_map;
use super::ops::sub_byte_da;
use super::records::{owner_reg, set_state, tile_7c_reg};
use super::state::{set_word_9a, start_timer, word_9a};
use super::walk::rec;
use crate::layout::units::LIST_OWNER;
use crate::port::{Ctx, Mem, port};
use crate::projectiles::spawn_pushed;
use crate::research::bonus;
use crate::sections::mana_reg;

/// Plays sound `code` for unit `slot` when the unit belongs to the viewed clan.
fn cast_sound(ctx: &mut Ctx, slot: u16, code: u16) {
    if owner_reg(ctx, slot) as u8 == LIST_OWNER.get(ctx) {
        sound_for_unit(ctx, slot, code, 0);
    }
}

/// Takes the mana cost of section `k` from unit `slot` ([`sub_byte_da`]).
fn pay(ctx: &mut Ctx, slot: u16, k: u8) {
    let cost = mana_reg(ctx, k) as u8;
    sub_byte_da(ctx, slot, cost);
}

/// Guest `0x473510`: unit `slot` casts section `k` on `target` (a tile for sections 0 and 4, a
/// unit slot for 1 to 3), with the section's sound (0x1e + `k`) when the caster belongs to the
/// viewed clan, then pays the section's mana ([`pay`]):
/// * 0: effect 0x1c (the sight disc) on the target tile.
/// * 1: timer bit 1 on the target unit and effect 0x1f on its tile. With fix C48 a unit whose clan has the
///   shield against spells may resist: the effect is seen, the timer does not start.
/// * 2: a copy of the target unit (same type and clan) on the first free tile in the rings
///   around it ([`free_in_rings`]; nothing, not even the cost, when there is none), placed on
///   the map with timer bit 2 and effect 0x20 (both ends on the free tile), and the target's
///   word +0x9a. For a type of classes 0xb-0xf and A, a type 9 unit is also made there for the
///   same clan, joined to the copy, with timer bit 2, the target's word +0x9a and state 0xe.
/// * 3: timer bit 3 on the target unit.
/// * 4: effect 0x1d from the caster's tile to the target tile, hit kind 1, the caster as the
///   attacker.
///
/// Other values of `k` do nothing.
#[port(
    0x473510,
    abi = "eax=slot:u16, edx=k:u8, ebx=target:u16",
    check = 0xb359_d5ee,
    clobbers = "eax, edx, ebx, eflags"
)]
pub fn cast(ctx: &mut Ctx, slot: u16, k: u8, target: u16) {
    // The frame: 4 saved registers and 0x14 bytes of locals.
    ctx.with_stack(0x24, |ctx, esp| match k {
        0 => {
            cast_sound(ctx, slot, 0x1e);
            spawn_pushed(ctx, 0x1c, target, target, 0, [0; 5]);
            pay(ctx, slot, 0);
        }
        1 => {
            cast_sound(ctx, slot, 0x1f);
            let r = rec(ctx, target);
            if !bonus::resists_spell(ctx, r.owner(ctx), r.kind(ctx)) {
                start_timer(ctx, target, 1);
            }
            let to = tile_7c_reg(ctx, target) as u16;
            let from = tile_7c_reg(ctx, target) as u16;
            spawn_pushed(ctx, 0x1f, from, to, 0, [0; 5]);
            pay(ctx, slot, 1);
        }
        2 => copy_unit(ctx, esp, slot, target),
        3 => {
            cast_sound(ctx, slot, 0x21);
            start_timer(ctx, target, 3);
            pay(ctx, slot, 3);
        }
        4 => {
            cast_sound(ctx, slot, 0x22);
            let from = tile_7c_reg(ctx, slot) as u16;
            spawn_pushed(ctx, 0x1d, from, target, 1, [slot as u32, 0, 0, 0, 0]);
            pay(ctx, slot, 4);
        }
        _ => {}
    });
}

/// Section 2 of [`cast`], with the original's locals at `esp`.
fn copy_unit(ctx: &mut Ctx, esp: u32, slot: u16, target: u16) {
    let owner = owner_reg(ctx, target) as u8;
    let tile = tile_7c_reg(ctx, target);
    let kind = super::kind(ctx, target).0 as u8;
    let free = free_in_rings(ctx, tile & 0xffff, target);
    ctx.wr32(esp + 0x10, free);
    cast_sound(ctx, slot, 0x20);
    let free = free & 0xffff;
    ctx.wr32(esp + 8, free);
    if free == 0xffff {
        return;
    }
    ctx.wr32(esp + 4, owner as u32);
    let new = spawn(ctx, free, 1, kind, owner);
    ctx.wr32(esp + 0xc, new);
    ctx.wr32(esp, new & 0xffff);
    let new = new as u16;
    place_on_map(ctx, new);
    if class_0b_0f(ctx, kind as u32) as u8 != 0 && class_a(ctx, kind) != 0 {
        let second = spawn(ctx, free, 1, 9, owner) as u16;
        start_timer(ctx, second, 2);
        join_leader(ctx, new, second);
        let v = word_9a(ctx, target) as u16;
        set_word_9a(ctx, second, v);
        set_state(ctx, second, 0xe);
    }
    start_timer(ctx, new, 2);
    spawn_pushed(ctx, 0x20, free as u16, free as u16, 0, [0; 5]);
    pay(ctx, slot, 2);
    let v = word_9a(ctx, target) as u16;
    set_word_9a(ctx, new, v);
}
