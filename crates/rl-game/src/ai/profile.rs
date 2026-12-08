//! The AI's tuning values: the original reads them from a profile file with a default, and in
//! this build the read is a stub that returns the default ([`super::profile_int_default`]), so
//! the defaults are the values.

use super::profile_int_default as default;
use crate::layout::ai::AI_PHASE_B;
use crate::port::{Ctx, Mem, port};
use crate::savefile;

/// Guest `0x484bc4`: sets the phase tables from their defaults: [`AI_PHASE_B`] (4 dwords, then
/// 0x498c4c (4), the quads at 0x498c60 (four dwords at a 16-byte stride: the first of each) and
/// the eight values at `ai_clan_b + 0x270`. The dword at +0x284 of the last must be 2 to 5, else
/// it is 5. Returns 0.
#[port(0x484bc4, frame = 0x8, abi = "-> eax", check = 0x46f1_d58d, clobbers = "eflags")]
pub fn load_phase_tables(ctx: &mut Ctx) -> u32 {
    let b = AI_PHASE_B;
    let values_b: [u32; 4] = [0x64, 0x320, 0x64, 0x3e8];
    for (k, d) in values_b.into_iter().enumerate() {
        let v = default(ctx, d);
        ctx.wr32(b + 4 * k as u32, v);
    }
    for (k, d) in [0x14, 5, 1, 1].into_iter().enumerate() {
        let v = default(ctx, d);
        ctx.wr32(0x498c4c + 4 * k as u32, v);
    }
    for (k, d) in [0, 0x1e, 0x1e, 0x14].into_iter().enumerate() {
        let v = default(ctx, d);
        ctx.wr32(0x498c60 + 0x10 * k as u32, v);
    }
    let ext = 0x51bcdc;
    for (k, d) in [0x64, 0x64, 0x64, 5, 0x50, 5].into_iter().enumerate() {
        let v = default(ctx, d);
        ctx.wr32(ext + 4 * k as u32, v);
    }
    let v = ctx.rd32(ext + 0x14) as i32;
    if !(2..=5).contains(&v) {
        ctx.wr32(ext + 0x14, 5);
    }
    for (k, d) in [3, 2].into_iter().enumerate() {
        let v = default(ctx, d);
        ctx.wr32(ext + 0x18 + 4 * k as u32, v);
    }
    0
}

/// Guest `0x48614c`: sets the zone tables from their defaults: [`crate::layout::ai::AI_ZONE_TABLE_A`]
/// (0x2904, 0xdac, 0x5dc, 0x3e8), [`crate::layout::ai::AI_ZONE_TABLE_B`] (5, 3, 0xf, 0xa), the 26
/// unit values at 0x498cf4 (the profile name is formatted first; the value stays what it was) and
/// six values at `ai_clan_c + 0x5654` (0xa, 0xa, 0x28, 0xa, 0xa, 0x1770). Returns 0.
#[port(0x48614c, frame = 0x30, abi = "-> eax", check = 0x4510_62df, clobbers = "eflags")]
pub fn load_zone_tables(ctx: &mut Ctx) -> u32 {
    for (k, d) in [0x2904, 0xdac, 0x5dc, 0x3e8].into_iter().enumerate() {
        let v = default(ctx, d);
        ctx.wr32(0x498cb0 + 4 * k as u32, v);
    }
    for (k, d) in [5, 3, 0xf, 0xa].into_iter().enumerate() {
        let v = default(ctx, d);
        ctx.wr32(0x498cc4 + 4 * k as u32, v);
    }
    for k in 0..0x1au32 {
        let a = 0x498cf4 + 4 * k;
        let cur = ctx.rd32(a);
        let v = default(ctx, cur);
        ctx.wr32(a, v);
    }
    for (k, d) in [0xa, 0xa, 0x28, 0xa, 0xa, 0x1770].into_iter().enumerate() {
        let v = default(ctx, d);
        ctx.wr32(0x521350 + 4 * k as u32, v);
    }
    0
}

/// Guest `0x484de4`: writes the block at `ai_clan + 0x1f0` (0x2a0 bytes) to the open file, then
/// returns 0.
#[port(0x484de4, frame = 0x4, abi = "", check = 0xcc56_9c33, clobbers = "eax, eflags")]
pub fn save_clans_tail(ctx: &mut Ctx) {
    savefile::write(ctx, crate::layout::ai::AiClan::BASE.wrapping_add(0x1f0), 0x2a0);
}

/// Guest `0x47fb15`: sets the AI up with its defaults: seeds the AI generator from the clock,
/// loads the single-head data file at `0x494f84` (a CRT call; `esi` and `edi` pass through), then
/// loads the default AI script and, while each step returns 0, the AI hook, phase tables, phase
/// values and zone tables. When all of them returned 0 the single-head block is freed again.
#[port(0x47fb15, abi = "esi=esi:u32, edi=edi:u32", check = 0xbe84_6f8c, clobbers = "eax, eflags")]
pub fn init_defaults(ctx: &mut Ctx, esi: u32, edi: u32) {
    super::zones::rand(ctx, 0);
    crate::crt::heap::load_single_head(ctx, 0x494f84, esi, edi);
    if crate::savegame::load_ai_script_default(ctx) != 0 || super::always_zero(ctx) != 0 {
        return;
    }
    if load_phase_tables(ctx) != 0 || super::init_phase_values(ctx) != 0 || load_zone_tables(ctx) != 0 {
        return;
    }
    // A tail jump.
    crate::crt::heap::__port_entry_free_single_head(ctx);
}
