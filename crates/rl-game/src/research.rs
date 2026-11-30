//! Research state per clan, lab workers and the item tables. Layout in
//! [`crate::layout::research`]; `docs/re/AI.md`, `docs/re/DEBUG.md`.

use crate::layout::research::{
    DISCOVERIES_THIS_MISSION, ITEM_TABLES, ITEMS_PER_AREA, LAB_WORKERS, ResearchItem, ResearchState,
};
use crate::port::{Ctx, Mem, port};

/// Guest `0x470554`: the lab discoveries of this mission for clan `i` (`DISCOVERIES_THIS_MISSION`).
#[port(0x470554, abi = "eax=i:u8 -> eax", check = 0x2f0d_bd83, clobbers = "eflags")]
pub fn discoveries(ctx: &mut Ctx, i: u8) -> u8 {
    DISCOVERIES_THIS_MISSION.get(ctx, i as u32)
}

/// Guest `0x470b37`: sets the area clan `i` is researching ([`ResearchState::area`]).
#[port(0x470b37, abi = "eax=i:u8, edx=area:u8", check = 0xe1f0_aa2e, clobbers = "eax, eflags")]
pub fn set_area(ctx: &mut Ctx, i: u8, area: u8) {
    ResearchState::at(i as u32).set_area(ctx, area);
}

/// Guest `0x470bf7`: adds `d` (wrapping) to the lab workers of clan `i`.
#[port(0x470bf7, abi = "eax=i:u8, edx=d:u16", check = 0x9b38_a71e, clobbers = "eax, eflags")]
pub fn add_lab_workers(ctx: &mut Ctx, i: u8, d: u16) {
    let v = LAB_WORKERS.get(ctx, i as u32).wrapping_add(d);
    LAB_WORKERS.set(ctx, i as u32, v);
}

/// Guest `0x470c3d`: the first dword of research item `i` of `area`. The original computes the
/// item's address from the area's table with no range check.
#[port(0x470c3d, abi = "eax=i:u16, edx=area:u16 -> eax", check = 0x68f8_4744, clobbers = "edx, eflags")]
pub fn item_word(ctx: &mut Ctx, i: u16, area: u16) -> u32 {
    let table = ITEM_TABLES[0].wrapping_add((area as u32).wrapping_mul(ITEMS_PER_AREA * ResearchItem::STRIDE));
    ctx.rd32(table.wrapping_add((i as u32).wrapping_mul(ResearchItem::STRIDE)))
}

/// Guest `0x4714f0`: copies the 64 bytes of the four [`ResearchState`] records onto the 64 bytes
/// after them, dword by dword.
#[port(0x4714f0, abi = "", check = 0xcbdb_da45, clobbers = "eax, eflags")]
pub fn copy_states(ctx: &mut Ctx) {
    let base = ResearchState::at(0).addr;
    for k in 0..16 {
        let v = ctx.rd32(base + 4 * k);
        ctx.wr32(base + 0x40 + 4 * k, v);
    }
}

/// Guest `0x4717a2`: the progress (a double) of clan `i`, pushed on the FPU stack. EAX returns
/// `i << 4`, the offset of its record.
#[port(0x4717a2, abi = "eax=i:u8 -> eax, st0", check = 0xe1f0_aa2e, clobbers = "eflags")]
pub fn progress(ctx: &mut Ctx, i: u8) -> (u32, f64) {
    ((i as u32) << 4, ResearchState::at(i as u32).progress(ctx))
}

/// Guest `0x4717b1`: the area clan `i` is researching.
#[port(0x4717b1, abi = "eax=i:u8 -> eax", check = 0xe1f0_aa2e, clobbers = "eflags")]
pub fn area(ctx: &mut Ctx, i: u8) -> u8 {
    ResearchState::at(i as u32).area(ctx)
}

/// Guest `0x4717c2`: the byte at `off` bytes into the record of clan `i` (the level bytes at
/// offset 0 and the area at 4 are the usual cases).
#[port(0x4717c2, abi = "eax=i:u8, edx=off:u16 -> eax", check = 0x8d19_2e05, clobbers = "eflags")]
pub fn record_byte(ctx: &mut Ctx, i: u8, off: u16) -> u8 {
    ctx.rd8(ResearchState::at(i as u32).addr.wrapping_add(off as u32))
}
