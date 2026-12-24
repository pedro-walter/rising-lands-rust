//! Resuming a unit's interrupted order (P3-022): the order word at +0xa0 says which state to put
//! the unit back into and from which saved fields. Field roles are inferred from the code.

use crate::buildings;
use crate::layout::buildings::BuildingFootprint;
use crate::layout::units::unit;
use crate::port::{Ctx, Mem, port};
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
    let r = unit(ctx, slot as u32).addr;
    match ctx.rd16(r + 0xa0) {
        0x18 => {
            let (f4, b8, b7) = (ctx.rd8(r + 0xf4), ctx.rd16(r + 0xb8), ctx.rd8(r + 0xb7));
            reset_to_state_2(ctx, slot);
            if ctx.rd8(r + 1) != 4 {
                return;
            }
            ctx.wr8(r + 0xf4, f4);
            if b7 == 5 || (b7 == 1 && slot != b8) {
                ctx.wr8(r + 2, 0x18);
                ctx.wr8(r + 0x8a, 0);
                ctx.wr8(r + 0xb7, b7);
                ctx.wr16(r + 0xb8, b8);
            }
        }
        2 | 3 | 7 => {
            ctx.wr8(r + 2, 2);
            let t = ctx.rd16(r + 0xa2);
            set_tile_7e_and_deselect(ctx, slot, t);
        }
        0xb | 0xf => match ctx.rd8(r + 1) {
            7 => {
                let b = ctx.rd16(r + 0xc0);
                if b != 0xffff {
                    reset_to_state_2(ctx, slot);
                    let c = buildings::area::occupied_centre(ctx, b) as u16;
                    set_tile_7e_and_deselect(ctx, slot, c);
                    ctx.wr8(r + 0x89, 0);
                    ctx.wr8(r + 2, 0xf);
                    ctx.wr16(r + 0xc0, b);
                    ctx.wr16(r + 0xb2, c);
                } else {
                    let kind = ctx.rd8(r + 0xbe);
                    let fp = BuildingFootprint::at(kind as u32);
                    let (w, h) = (fp.width(ctx) as u32, fp.height(ctx) as u32);
                    let anchor = (ctx.rd16(r + 0xb2) as u32).wrapping_add(buildings::type_flags(ctx, kind));
                    let rows = (h - h / 2) << 8;
                    let off = (w - w / 2).wrapping_sub(1).wrapping_add(rows.wrapping_sub(0x100));
                    start_build(ctx, slot, kind, anchor.wrapping_sub(off) & 0xffff);
                }
            }
            6 => {
                let other = ctx.rd16(r + 0xc0);
                reset_to_state_2(ctx, slot);
                let t = unit(ctx, other as u32).next_tile(ctx);
                set_tile_7e_and_deselect(ctx, slot, t);
                ctx.wr8(r + 0x89, 0);
                ctx.wr8(r + 2, 0xf);
                ctx.wr16(r + 0xb2, t);
                ctx.wr16(r + 0xc0, other);
            }
            _ => {}
        },
        1 => {
            let (mode, target) = (ctx.rd8(r + 0xb7), ctx.rd16(r + 0xb8));
            start_attack(ctx, slot, mode, target);
        }
        0x11 => {
            ctx.wr8(r + 0x82, 2);
            let v = ctx.rd16(r + 0x84);
            ctx.wr16(r + 0x84, 0);
            ctx.wr16(r + 0x80, v);
        }
        0x12 => {
            ctx.wr8(r + 2, 0x12);
            let t = ctx.rd16(r + 0xb2);
            ctx.wr8(r + 0x89, 0);
            set_tile_7e_and_deselect(ctx, slot, t);
        }
        0x14 => {
            let (s82, s80, s84) = (ctx.rd8(r + 0x82), ctx.rd16(r + 0x80), ctx.rd8(r + 0x84));
            let b = ctx.rd16(r + 0xc0);
            ctx.wr8(r + 2, 0x14);
            ctx.wr8(r + 0x89, 0);
            let c = buildings::area::occupied_centre(ctx, b) as u16;
            ctx.wr16(r + 0xb2, c);
            ctx.wr16(r + 0xc0, b);
            set_tile_7e_and_deselect(ctx, slot, c);
            restore_80_84(ctx, r, s80, s82, s84);
        }
        5 => {
            let (s82, s80, s84) = (ctx.rd8(r + 0x82), ctx.rd16(r + 0x80), ctx.rd8(r + 0x84));
            let t = ctx.rd16(r + 0xb2);
            reset_to_state_2(ctx, slot);
            set_tile_7e_and_deselect(ctx, slot, t);
            ctx.wr8(r + 0x89, 0);
            ctx.wr8(r + 2, 5);
            ctx.wr16(r + 0xb2, t);
            restore_80_84(ctx, r, s80, s82, s84);
        }
        0xd => {
            let b = ctx.rd16(r + 0xc0);
            if b != 0xffff {
                enter_building(ctx, slot, b);
                return;
            }
            let other = ctx.rd16(r + 0xb8);
            if other == 0xffff {
                return;
            }
            let t = unit(ctx, other as u32).tile(ctx);
            set_tile_7e_and_deselect(ctx, slot, t);
            ctx.wr16(r + 0xc0, 0xffff);
            ctx.wr8(r + 2, 0xd);
            ctx.wr16(r + 0xb8, other);
        }
        0x10 => {
            let t = ctx.rd16(r + 0xb2);
            reset_to_state_2(ctx, slot);
            set_tile_7e_and_deselect(ctx, slot, t);
            ctx.wr8(r + 2, 0x10);
            ctx.wr8(r + 0x89, 0);
            ctx.wr16(r + 0xb2, t);
        }
        _ => {
            let t = ctx.rd16(r + 0x7c);
            send_to(ctx, slot, t);
        }
    }
}

/// Puts back the words at +0x80 and +0x84 and the byte at +0x82 of the unit record at `r`.
fn restore_80_84(ctx: &mut Ctx, r: u32, s80: u16, s82: u8, s84: u8) {
    ctx.wr8(r + 0x82, s82);
    ctx.wr16(r + 0x80, s80);
    ctx.wr16(r + 0x84, s84 as u16);
}
