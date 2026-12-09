//! Looking for a free tile around a building for a unit to stand on (P3-016).

use crate::buildings::area::corner_block_free;
use crate::buildings::sequence_byte_reg;
use crate::layout::buildings::{Building, BuildingFootprint};
use crate::map::tiles::tile_flags_any;
use crate::port::{Ctx, Mem, port};
use crate::units;
use crate::units::kinds::class_0b_0f;

/// The scan shared by `0x41d570` and `0x41d74f`: a window of 7 by 7 tiles around the centre of
/// building `id`'s footprint (the centre tile itself excluded, the map edges respected). A tile
/// qualifies when it has no flag bit 0, its offset passes the building type's byte table
/// ([`sequence_byte_reg`]) and either unit `slot`'s type is not one of 0xb-0xf or the building
/// accepts the tile ([`corner_block_free`]). Returns the tile, or `not_found` (`None`: the
/// scan's base value) when none qualifies.
///
/// The window's row offset is read through a stale upper half, and the tile keeps the scan base's
/// upper bits: both are as the original leaves them (the stale word is the upper half of the row
/// offset's dword local, 0x1e bytes below the entry ESP).
fn scan(ctx: &mut Ctx, id: u16, slot: u16, not_found: Option<u32>) -> u32 {
    let stale = ctx.rd16(ctx.sp().wrapping_sub(0x1e)) as u32;
    let b = Building::at(id as u32);
    let kind = b.kind(ctx);
    let fp = BuildingFootprint::at(kind as u32);
    let (w, h) = (fp.width(ctx) as u32, fp.height(ctx) as u32);
    let tile = b.tile(ctx) as u32;
    let centre = (((h as u16 >> 1) as u32) << 8).wrapping_add((w as u16 >> 1) as u32).wrapping_add(tile) as u16;
    let (x0, y0) = ((centre & 0xff) as i32, (centre >> 8) as i32);
    let step = w.wrapping_sub(2);
    let base = tile.wrapping_add((h.wrapping_sub(1) << 8).wrapping_add(step)).wrapping_sub(0x202);
    let mut rowoff: u16 = 0xfe00;
    for i in -2..=4i32 {
        let row = rowoff;
        rowoff = rowoff.wrapping_add(0x100);
        if !(0..0x100).contains(&(y0 + i)) {
            continue;
        }
        let mut cur = base.wrapping_add(0xfffe).wrapping_add((stale << 16) | row as u32);
        for j in -2..=4i32 {
            let here = cur;
            cur = cur.wrapping_add(1);
            if !(0..0x100).contains(&(x0 + j)) || (j == 0 && i == 0) {
                continue;
            }
            let t = here & 0xffff;
            if tile_flags_any(ctx, t, 1) & 0xff != 0 {
                continue;
            }
            let index = (step as i32).wrapping_mul(i).wrapping_add(j) as u32 & 0xffff;
            if sequence_byte_reg(ctx, kind, index) & 0xff == 0 {
                continue;
            }
            let unit_kind = units::kind(ctx, slot).0 & 0xff;
            if class_0b_0f(ctx, unit_kind) & 0xff == 0 || corner_block_free(ctx, id, t) & 0xff != 0 {
                return here;
            }
        }
    }
    not_found.unwrap_or(base)
}

/// Guest `0x41d570`: the first qualifying tile of [`scan`] for unit `slot` and building `id`, or
/// the scan's base value (the tile of the building plus its height and width less 3 and 4) when
/// there is none.
#[port(0x41d570, abi = "eax=id:u16, edx=slot:u16 -> eax", check = 0xebcc_1dda, clobbers = "edx, eflags")]
pub fn free_tile_or_base(ctx: &mut Ctx, id: u16, slot: u16) -> u32 {
    scan(ctx, id, slot, None)
}

/// Guest `0x41d74f`: as [`free_tile_or_base`] but `0xffff` when no tile qualifies.
#[port(0x41d74f, abi = "eax=id:u16, edx=slot:u16 -> eax", check = 0xebcc_1dda, clobbers = "edx, eflags")]
pub fn free_tile(ctx: &mut Ctx, id: u16, slot: u16) -> u32 {
    scan(ctx, id, slot, Some(0xffff))
}
