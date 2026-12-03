//! The tiles a building under construction claims as it goes up (P3-015).

use crate::layout::buildings::Building;
use crate::layout::map::TILE_CLASS_PTR;
use crate::map::claim_tile;
use crate::port::{Ctx, Mem, port};

/// Tile classes the construction claims (`';'` to `'A'`).
const C3B: u8 = 0x3b;
const C3C: u8 = 0x3c;
const C3D: u8 = 0x3d;
const C3F: u8 = 0x3f;
const C40: u8 = 0x40;
const C41: u8 = 0x41;

/// Building `id`'s tile and record, for `0x41e260`.
struct Site {
    tile: u16,
    b: Building,
}

impl Site {
    /// Claims the tile at `off` from the building's tile (16-bit wrap).
    fn claim(&self, ctx: &mut Ctx, off: u16, class: u8) {
        claim_tile(ctx, self.tile.wrapping_add(off), class);
    }

    /// Clears the class byte at `off` from the building's tile (no wrap at 16 bits).
    fn clear(&self, ctx: &mut Ctx, off: u32) {
        let a = TILE_CLASS_PTR.get(ctx).wrapping_add(self.tile as u32).wrapping_add(off);
        ctx.wr8(a, 0);
    }

    /// The construction progress word (+0x84), read afresh each time as the original does.
    fn p(&self, ctx: &Ctx) -> u16 {
        ctx.rd16(self.b.addr + 0x84)
    }
}

/// Guest `0x41e260`: claims the tile classes of building `id`'s site for its type and the
/// progress word at +0x84: a fixed set of tiles, then one or two more chosen by thresholds of the
/// progress (a few types also clear class bytes). Types 9, 0xc and above 0x15, and progress
/// past the type's last threshold, claim only the fixed set. The offsets are from the building's
/// tile; the shared tails of the original are inlined.
#[port(0x41e260, abi = "eax=id:u16", check = 0xc566_9863, clobbers = "eax, eflags")]
pub fn claim_site(ctx: &mut Ctx, id: u16) {
    let b = Building::at(id as u32);
    let s = Site { tile: b.tile(ctx), b };
    // `end` is the last claim of most paths: the class at `off`.
    let end = |ctx: &mut Ctx, off: u16, class: u8| s.claim(ctx, off, class);
    match b.kind(ctx) {
        0 => {
            s.claim(ctx, 0, C3D);
            s.claim(ctx, 1, C3B);
            let p = s.p(ctx);
            if p < 0x82 {
                end(ctx, 0x100, C40);
            } else if s.p(ctx) < 0xa0 {
                end(ctx, 0x101, C41);
            }
        }
        1 => {
            s.claim(ctx, 0x101, C3D);
            s.claim(ctx, 0x102, C3B);
            s.claim(ctx, 0x203, C3B);
            s.claim(ctx, 0x202, C3C);
            s.claim(ctx, 0x201, C3B);
            if s.p(ctx) < 0x50 {
                end(ctx, 0x200, C40);
            } else if s.p(ctx) < 0x6e {
                end(ctx, 0x303, C41);
            } else if s.p(ctx) < 0x8c {
                end(ctx, 0x302, C3F);
            } else if s.p(ctx) < 0xa0 {
                s.claim(ctx, 0x300, C3F);
                end(ctx, 0x301, C40);
            }
        }
        k @ (2 | 6 | 8) => {
            s.claim(ctx, 0x201, C3C);
            s.claim(ctx, 0x203, C3D);
            s.claim(ctx, 0x302, C3C);
            s.claim(ctx, 0x203, C3B);
            let (first, second) = if k == 8 { (0x32, 0x78) } else { (0x28, 0x50) };
            if s.p(ctx) < first {
                return end(ctx, 0x104, C3F);
            }
            if s.p(ctx) < second {
                // Type 6 claims one row lower than types 2 and 8.
                s.claim(ctx, if k == 6 { 0x302 } else { 0x202 }, C40);
                return end(ctx, 0x305, C3F);
            }
            let third = if k == 8 { 0xaa } else { 0x82 };
            if s.p(ctx) < third {
                s.claim(ctx, 0x300, C3F);
                return end(ctx, 0x301, C40);
            }
            let last = if k == 8 { 0xbe } else { 0xa0 };
            if s.p(ctx) < last {
                s.claim(ctx, 0x303, C41);
                end(ctx, 0x304, C40);
            }
        }
        3 => {
            for off in [0x101, 0x103, 0x102, 0x203] {
                s.clear(ctx, off);
            }
            s.claim(ctx, 0x101, C3D);
            s.claim(ctx, 0x103, C3B);
            s.claim(ctx, 0x102, C3B);
            s.claim(ctx, 0x203, C3C);
            if s.p(ctx) < 0x50 {
                s.clear(ctx, 0x104);
                end(ctx, 0x104, C3F);
            } else if s.p(ctx) < 0x82 {
                s.clear(ctx, 0x100);
                end(ctx, 0x100, C41);
            } else if s.p(ctx) < 0xb4 {
                s.clear(ctx, 0x200);
                s.clear(ctx, 0x202);
                s.claim(ctx, 0x200, C40);
                end(ctx, 0x202, C41);
            }
        }
        4 => {
            s.clear(ctx, 0);
            s.clear(ctx, 1);
            s.claim(ctx, 0, C3B);
            s.claim(ctx, 1, C3D);
            if s.p(ctx) < 0x5a {
                s.clear(ctx, 0x102);
                end(ctx, 0x102, C3F);
            } else if s.p(ctx) < 0x82 {
                s.clear(ctx, 0x100);
                end(ctx, 0x100, C40);
            } else if s.p(ctx) < 0xbe {
                s.clear(ctx, 0x201);
                end(ctx, 0x201, C41);
            }
        }
        5 => {
            s.claim(ctx, 0x300, C3F);
            s.claim(ctx, 3, C3C);
            s.claim(ctx, 0x202, C3C);
            s.claim(ctx, 0x102, C3D);
            if s.p(ctx) < 0x32 {
                s.claim(ctx, 0x203, C40);
            }
            if s.p(ctx) < 0x50 {
                s.claim(ctx, 0x101, C3F);
            }
            let p = s.p(ctx);
            if p < 0x6e {
                s.claim(ctx, 0x301, C40);
                end(ctx, 0x200, C3F);
            } else if p < 0x8c {
                end(ctx, 0x302, C41);
            } else if p < 0xa0 {
                end(ctx, 0x304, C40);
            }
        }
        7 => {
            s.claim(ctx, 0x103, C3B);
            s.claim(ctx, 0x102, C3C);
            s.claim(ctx, 0x101, C3C);
            s.claim(ctx, 0x200, C3D);
            s.claim(ctx, 0x201, C3B);
            if s.p(ctx) < 0x46 {
                end(ctx, 0x203, C3F);
            } else if s.p(ctx) < 0x82 {
                end(ctx, 0x202, C41);
            } else if s.p(ctx) < 0xb4 {
                end(ctx, 0x201, C41);
            }
        }
        0xa | 0xb => {
            s.claim(ctx, 1, C3B);
            let p = s.p(ctx);
            if p < 0x3c {
                end(ctx, 0x102, C3F);
            } else if p < 0x78 {
                end(ctx, 0x100, C40);
            } else if p < 0xb4 {
                end(ctx, 0x101, C3F);
            }
        }
        0xd => {
            s.claim(ctx, 0x101, C3D);
            s.claim(ctx, 0x103, C3B);
            s.claim(ctx, 0x102, C3C);
            let p = s.p(ctx);
            if p < 0x78 {
                end(ctx, 0x201, C3F);
            } else if p < 0x96 {
                end(ctx, 0x202, C41);
            } else if p < 0xb4 {
                end(ctx, 0x200, C40);
            }
        }
        0xe => {
            s.claim(ctx, 0x103, C3B);
            s.claim(ctx, 0x102, C3C);
            s.claim(ctx, 0x101, C3C);
            s.claim(ctx, 0x200, C3D);
            s.claim(ctx, 0x201, C3B);
            let p = s.p(ctx);
            if p < 0x5a {
                end(ctx, 0x203, C3F);
            } else if p < 0x8c {
                end(ctx, 0x302, C41);
            } else if p < 0xb4 {
                s.claim(ctx, 0x200, C40);
                end(ctx, 0x301, C41);
            }
        }
        0xf | 0x14 => {
            s.claim(ctx, 0x202, C3B);
            s.claim(ctx, 0x101, C3C);
            s.claim(ctx, 0x202, C3D);
            let p = s.p(ctx);
            if p < 0x3c {
                end(ctx, 0x303, C3F);
            } else if p < 0x78 {
                end(ctx, 0x302, C41);
            } else if p < 0xb4 {
                s.claim(ctx, 0x301, C40);
                end(ctx, 0x303, C40);
            }
        }
        0x10 => {
            s.claim(ctx, 0x102, C3B);
            s.claim(ctx, 0x101, C3C);
            s.claim(ctx, 0x200, C3C);
            s.claim(ctx, 0x202, C3D);
            let p = s.p(ctx);
            if p < 0x5a {
                end(ctx, 0x302, C3F);
            } else if p < 0x78 {
                s.claim(ctx, 0x303, C41);
                end(ctx, 0x300, C40);
            } else if p < 0xb4 {
                s.claim(ctx, 0x301, C41);
                end(ctx, 0x304, C40);
            }
        }
        0x11 => {
            s.claim(ctx, 1, C3B);
            s.claim(ctx, 0x101, C3C);
            // Below 0x3c nothing more is claimed.
            let p = s.p(ctx);
            if (0x3c..0x78).contains(&p) {
                end(ctx, 0, C3F);
            } else if (0x78..0xb4).contains(&p) {
                end(ctx, 1, C41);
            }
        }
        0x12 => {
            s.claim(ctx, 0x202, C3B);
            s.claim(ctx, 0x101, C3C);
            s.claim(ctx, 0x202, C3D);
            let p = s.p(ctx);
            if p < 0x3c {
                end(ctx, 0x103, C40);
            } else if p < 0x78 {
                s.claim(ctx, 0x201, C40);
                end(ctx, 0x202, C41);
            } else if p < 0xb4 {
                s.claim(ctx, 0x201, C40);
                end(ctx, 0x203, C41);
            }
        }
        0x13 | 0x15 => {
            s.claim(ctx, 0x100, C3B);
            s.claim(ctx, 0x101, C3C);
            let p = s.p(ctx);
            if p < 0x3c {
                end(ctx, 0x202, C3F);
            } else if p < 0x78 {
                end(ctx, 0x200, C40);
            } else if p < 0xb4 {
                end(ctx, 0x201, C41);
            }
        }
        _ => {}
    }
}
