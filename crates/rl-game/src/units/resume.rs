//! Resuming a unit's interrupted order (P3-022): the order word at +0xa0 says which state to put
//! the unit back into and from which saved fields. Field roles are inferred from the code.

use crate::buildings;
use crate::layout::buildings::BuildingFootprint;
use crate::layout::units::{Unit, unit};
use crate::port::{Ctx, port};
use crate::units::ops::{enter_building, reset_to_state_2, set_tile_7e_and_deselect};
use crate::units::orders::{send_to, start_attack, start_build};

/// Guest `0x45315f`: puts unit `slot` back on the order saved in its word at +0xa0:
/// * 1: attacks again ([`start_attack`] with the mode at +0xb7 and the target at +0xb8);
/// * 2, 3, 7: state 2 aimed at the tile at +0xa2;
/// * 5: state 5 back to its tile at +0xb2, keeping the words at +0x80 and +0x84 and the byte at
///   +0x82 over the reset;
/// * 0xb, 0xf: a type 7 unit goes back to the building at +0xc0 (state 0xf at its centre) or, with
///   none, builds the type at +0xbe again at the site its tile at +0xb2 is the anchor of
///   ([`start_build`]); a type 6 unit goes back to the unit at +0xc0 (state 0xf at its tile);
/// * 0xd: enters the building at +0xc0 again, or with none follows the unit at +0xb8 (state 0xd);
/// * 0x10, 0x12: that state, aimed at the tile at +0xb2 (0x10 after a reset);
/// * 0x11: the byte at +0x82 becomes 2 and the word at +0x84 moves to +0x80;
/// * 0x14: state 0x14 bound for the centre of the building at +0xc0, keeping +0x80..+0x84;
/// * 0x18: a type 4 unit, after the reset, keeps its byte at +0xf4 and goes back to state 0x18
///   with the target mode and word (+0xb7, +0xb8) when the mode is 5, or 1 with a target other
///   than itself;
/// * anything else: sent to its tile at +0x7c ([`send_to`]).
#[port(0x45315f, frame = 0x40, abi = "eax=slot:u16", check = 0x4ab0_a2b6, clobbers = "eax, eflags")]
pub fn resume_order(ctx: &mut Ctx, slot: u16) {
    let r = unit(ctx, slot as u32);
    match r.order(ctx) {
        0x18 => {
            let (f4, b8, b7) = (r.spell(ctx), r.target(ctx), r.target_mode(ctx));
            reset_to_state_2(ctx, slot);
            if r.kind(ctx) != 4 {
                return;
            }
            r.set_spell(ctx, f4);
            if b7 == 5 || (b7 == 1 && slot != b8) {
                r.set_state(ctx, 0x18);
                r.set_attack_phase(ctx, 0);
                r.set_target_mode(ctx, b7);
                r.set_target(ctx, b8);
            }
        }
        2 | 3 | 7 => {
            r.set_state(ctx, 2);
            let t = r.order_tile(ctx);
            set_tile_7e_and_deselect(ctx, slot, t);
        }
        0xb | 0xf => match r.kind(ctx) {
            7 => {
                let b = r.order_target(ctx);
                if b != 0xffff {
                    reset_to_state_2(ctx, slot);
                    let c = buildings::area::occupied_centre(ctx, b) as u16;
                    set_tile_7e_and_deselect(ctx, slot, c);
                    r.set_phase(ctx, 0);
                    r.set_state(ctx, 0xf);
                    r.set_order_target(ctx, b);
                    r.set_work_tile(ctx, c);
                } else {
                    let kind = r.site_kind(ctx);
                    let fp = BuildingFootprint::at(kind as u32);
                    let (w, h) = (fp.width(ctx) as u32, fp.height(ctx) as u32);
                    let anchor = (r.work_tile(ctx) as u32).wrapping_add(buildings::type_flags(ctx, kind));
                    let rows = (h - h / 2) << 8;
                    let off = (w - w / 2).wrapping_sub(1).wrapping_add(rows.wrapping_sub(0x100));
                    start_build(ctx, slot, kind, anchor.wrapping_sub(off) & 0xffff);
                }
            }
            6 => {
                let other = r.order_target(ctx);
                reset_to_state_2(ctx, slot);
                let t = unit(ctx, other as u32).next_tile(ctx);
                set_tile_7e_and_deselect(ctx, slot, t);
                r.set_phase(ctx, 0);
                r.set_state(ctx, 0xf);
                r.set_work_tile(ctx, t);
                r.set_order_target(ctx, other);
            }
            _ => {}
        },
        1 => {
            let (mode, target) = (r.target_mode(ctx), r.target(ctx));
            start_attack(ctx, slot, mode, target);
        }
        0x11 => {
            r.set_dest_mode(ctx, 2);
            let v = r.action_arg(ctx);
            r.set_action_arg(ctx, 0);
            r.set_dest(ctx, v);
        }
        0x12 => {
            r.set_state(ctx, 0x12);
            let t = r.work_tile(ctx);
            r.set_phase(ctx, 0);
            set_tile_7e_and_deselect(ctx, slot, t);
        }
        0x14 => {
            let (s82, s80, s84) = (r.dest_mode(ctx), r.dest(ctx), r.action_marker(ctx));
            let b = r.order_target(ctx);
            r.set_state(ctx, 0x14);
            r.set_phase(ctx, 0);
            let c = buildings::area::occupied_centre(ctx, b) as u16;
            r.set_work_tile(ctx, c);
            r.set_order_target(ctx, b);
            set_tile_7e_and_deselect(ctx, slot, c);
            restore_80_84(ctx, r, s80, s82, s84);
        }
        5 => {
            let (s82, s80, s84) = (r.dest_mode(ctx), r.dest(ctx), r.action_marker(ctx));
            let t = r.work_tile(ctx);
            reset_to_state_2(ctx, slot);
            set_tile_7e_and_deselect(ctx, slot, t);
            r.set_phase(ctx, 0);
            r.set_state(ctx, 5);
            r.set_work_tile(ctx, t);
            restore_80_84(ctx, r, s80, s82, s84);
        }
        0xd => {
            let b = r.order_target(ctx);
            if b != 0xffff {
                enter_building(ctx, slot, b);
                return;
            }
            let other = r.target(ctx);
            if other == 0xffff {
                return;
            }
            let t = unit(ctx, other as u32).tile(ctx);
            set_tile_7e_and_deselect(ctx, slot, t);
            r.set_order_target(ctx, 0xffff);
            r.set_state(ctx, 0xd);
            r.set_target(ctx, other);
        }
        0x10 => {
            let t = r.work_tile(ctx);
            reset_to_state_2(ctx, slot);
            set_tile_7e_and_deselect(ctx, slot, t);
            r.set_state(ctx, 0x10);
            r.set_phase(ctx, 0);
            r.set_work_tile(ctx, t);
        }
        _ => {
            let t = r.next_tile(ctx);
            send_to(ctx, slot, t);
        }
    }
}

/// Puts back the words at +0x80 and +0x84 and the byte at +0x82 of the unit record at `r`.
fn restore_80_84(ctx: &mut Ctx, r: Unit, s80: u16, s82: u8, s84: u8) {
    r.set_dest_mode(ctx, s82);
    r.set_dest(ctx, s80);
    r.set_action_arg(ctx, s84 as u16);
}
