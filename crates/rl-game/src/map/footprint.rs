//! The footprint table ([`Footprint`]): loading it from a save and counting a tile's footprint
//! up and down in the aux plane (P3-036).

use crate::layout::map::{Footprint, TILE_AUX_PTR, TILE_IMAGES_PTR};
use crate::map::find_footprint;
use crate::port::{Ctx, Mem, port};

/// Guest `0x47534a`: reads the footprint table from the open save file: a word count, then
/// `count` entries of 4 bytes; the anchors of the entries from `count` up to 20 are cleared. The
/// count is read into the original's frame.
#[port(0x47534a, abi = "", check = 0x6611_713a, clobbers = "eax, eflags")]
pub fn load(ctx: &mut Ctx) {
    ctx.with_stack(0x10, |ctx, esp| {
        crate::savefile::read(ctx, esp, 2);
        let count = ctx.rd16(esp);
        let mut i = 0u16;
        while i < count {
            crate::savefile::read(ctx, Footprint::BASE + i as u32 * 4, 4);
            i = i.wrapping_add(1);
        }
        while (i as u32) < 0x14 {
            ctx.wr16(Footprint::BASE + i as u32 * 4, 0);
            i = i.wrapping_add(1);
        }
    });
}

/// Adds `delta` to the aux byte of the anchor tile of the footprint `tile` matches, and of the
/// tile after it. Nothing when no entry matches.
fn bump_aux(ctx: &mut Ctx, tile: u16, delta: u8) {
    let index = find_footprint(ctx, tile) & 0xffff;
    if index == 0xffff {
        return;
    }
    let anchor = Footprint::at(index).anchor(ctx) as u32;
    for off in 0..2 {
        let a = TILE_AUX_PTR.get(ctx).wrapping_add(anchor + off);
        let v = ctx.rd8(a).wrapping_add(delta);
        ctx.wr8(a, v);
    }
}

/// Guest `0x4754a7`: raises the aux bytes of the footprint of `tile` ([`bump_aux`]).
#[port(0x4754a7, frame = 0x4, abi = "eax=tile:u16", check = 0x08f1_7960, clobbers = "eax, eflags")]
pub fn aux_up(ctx: &mut Ctx, tile: u16) {
    bump_aux(ctx, tile, 1);
}

/// Guest `0x4754de`: lowers the aux bytes of the footprint of `tile` ([`bump_aux`]).
#[port(0x4754de, frame = 0x4, abi = "eax=tile:u16", check = 0xc1f2_9c9b, clobbers = "eax, eflags")]
pub fn aux_down(ctx: &mut Ctx, tile: u16) {
    bump_aux(ctx, tile, 0xff);
}

/// Guest `0x4755a7`: takes one off the count (+0x2) of the footprint `tile` matches. A count of
/// 2 or more just drops (answer 1). Otherwise the count becomes 0 and the two tile images at the
/// anchor become 0x1db and 0x1dc. The answer is 0 when no entry matches; else the count it
/// found (0 or 1) in the low word of the caller's EBX, which is kept above.
#[port(0x4755a7, frame = 0x10, abi = "eax=tile:u16, ebx=ebx:u32 -> eax", check = 0xf92f_e0f2, clobbers = "eflags")]
pub fn wear_down(ctx: &mut Ctx, tile: u16, ebx: u32) -> u32 {
    let index = find_footprint(ctx, tile) & 0xffff;
    if index == 0xffff {
        return 0;
    }
    let entry = Footprint::at(index);
    let count = entry.value(ctx);
    if count > 1 {
        entry.set_value(ctx, count - 1);
        return 1;
    }
    entry.set_value(ctx, 0);
    let at = TILE_IMAGES_PTR.get(ctx).wrapping_add(entry.anchor(ctx) as u32 * 2);
    ctx.wr16(at, 0x1db);
    ctx.wr16(at.wrapping_add(2), 0x1dc);
    (ebx & 0xffff_0000) | count as u32
}
