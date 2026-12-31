//! Selecting the units of a clan inside a rectangle (P3-047).

use crate::layout::units::{LIST_OWNER, Unit, unit};
use crate::lists;
use crate::misc::bits::swap_words;
use crate::port::{Ctx, Mem, port};
use crate::sound::release_channel_at_jump;
use crate::units::events::sound_for_unit;
use crate::units::kinds::class_0b_10;
use crate::units::ops::{byte_72, in_rect_reg, is_active};
use crate::units::records::{owner, state_reg};

const LISTS: u32 = 0x508728;

fn rec(ctx: &Ctx, slot: u16) -> Unit {
    unit(ctx, slot as u32)
}

/// Whether the unit can be selected: active, not in state 0xe, not a type 0x10 in state 0xd whose
/// byte at +0xab is not 0x32, and with the byte at +0x72 set ([`byte_72`]).
fn selectable(ctx: &mut Ctx, slot: u16) -> bool {
    if !is_active(ctx, slot) {
        return false;
    }
    let r = rec(ctx, slot);
    let state = r.state(ctx);
    if state == 0xe {
        return false;
    }
    if r.kind(ctx) == 0x10 && state == 0xd && r.mode(ctx) != 0x32 {
        return false;
    }
    byte_72(ctx, slot) & 0xff != 0
}

/// Fix C55: whether [`select_in_rect`] would select a unit, which it does when the order runs.
pub fn any_in_rect(ctx: &mut Ctx, clan: u8, a: u16, b: u16) -> bool {
    let order = |p: u16, q: u16| (p.min(q), p.max(q));
    let ((x0, x1), (y0, y1)) = (order(a & 0xff, b & 0xff), order(a >> 8, b >> 8));
    (0..0x320u16).any(|slot| {
        selectable(ctx, slot)
            && owner(ctx, slot) == clan
            && ctx.with_stack(8, |ctx, esp| {
                ctx.wr32(esp + 4, y1 as u32);
                in_rect_reg(ctx, slot, x0, x1, y0) as u8 != 0
            })
    })
}

/// Guest `0x4742dc`: for every unit of `clan` that can be selected ([`selectable`]), clears its
/// list flag (+0xbd) and takes it off the unit list ([`lists::remove`]); then, when the unit is
/// inside the rectangle (two packed corners `a` and `b`, `y << 8 | x`, each pair of bounds put in
/// order), appends it to the list of its clan (up to 0xff) and sets its flag. The first unit
/// that is selected, not of type 0xa, in the clan being played and not of type 0xb-0x10, makes
/// that clan hear a sound: 0x16 (after releasing its channel at +0x104) for a type 7 unit in
/// state 0xb or 0xf, else 8.
#[port(0x4742dc, abi = "eax=clan:u8, edx=a:u16, ebx=b:u16", check = 0x4797_00b4, clobbers = "eax, edx, ebx, eflags")]
pub fn select_in_rect(ctx: &mut Ctx, clan: u8, a: u16, b: u16) {
    // Three saved registers and 0x1c bytes of locals; the rectangle test's stack argument goes
    // where the other calls' return address does.
    ctx.with_stack(0x28, |ctx, top| {
        let l = top + 8;
        let (a_hi, a_lo) = (a as u32 / 0x100, a as u32 % 0x100);
        let (b_hi, b_lo) = (b as u32 / 0x100, b as u32 % 0x100);
        ctx.wr32(l, a_hi);
        ctx.wr32(l + 4, b_hi);
        ctx.wr32(l + 8, a_lo);
        ctx.wr32(l + 0x10, b_lo);
        ctx.wr32(l + 0xc, 0);
        if (ctx.rd16(l + 0x10)) < ctx.rd16(l + 8) {
            swap_words(ctx, l + 0x10, l + 8);
        }
        if ctx.rd16(l) > ctx.rd16(l + 4) {
            swap_words(ctx, l, l + 4);
        }
        let mut played = false;
        let mut si: u16 = 0;
        while si < 0x320 {
            let slot = si;
            si += 1;
            if !selectable(ctx, slot) {
                continue;
            }
            if owner(ctx, slot) != clan {
                continue;
            }
            let r = rec(ctx, slot);
            if r.list_flag(ctx) != 0 {
                r.set_list_flag(ctx, 0);
                let o = owner(ctx, slot);
                lists::remove(ctx, slot, o);
            }
            let (x0, x1, y0, y1) = (ctx.rd16(l + 8), ctx.rd16(l + 0x10), ctx.rd16(l), ctx.rd16(l + 4));
            ctx.wr32(top - 4, y1 as u32);
            // The pushed bottom edge, then the return address (the test pops the edge itself).
            if ctx.with_stack(8, |ctx, _| in_rect_reg(ctx, slot, x0, x1, y0)) & 0xff == 0 {
                continue;
            }
            if selectable(ctx, slot) && owner(ctx, slot) == clan {
                let r = rec(ctx, slot);
                if r.list_flag(ctx) == 0 {
                    let list = LISTS + ((clan as u32) << 9);
                    let n = ctx.rd16(list) as u32;
                    if n < 0xff {
                        ctx.wr16(list, (n + 1) as u16);
                        ctx.wr16(list + (n + 1) * 2, slot);
                        r.set_list_flag(ctx, 1);
                    }
                }
            }
            if !played {
                let kind = rec(ctx, slot).kind(ctx);
                if kind != 0xa && clan == LIST_OWNER.get(ctx) && class_0b_10(ctx, kind as u32) & 0xff == 0 {
                    played = true;
                    let r = rec(ctx, slot);
                    if kind == 7 && matches!(state_reg(ctx, slot) & 0xff, 0xb | 0xf) {
                        release_channel_at_jump(ctx, r.index_place());
                        sound_for_unit(ctx, slot, 0x16, 0);
                    } else {
                        sound_for_unit(ctx, slot, 8, 0);
                    }
                }
            }
        }
    });
}
