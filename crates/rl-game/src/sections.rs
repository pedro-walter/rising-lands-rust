//! The INI section records ([`crate::layout::sections::IniSection`]): five records of 46 bytes,
//! read by these accessors. The loader that fills them (`0x474785`) is not ported.

use crate::layout::sections::IniSection;
use crate::port::{Ctx, Mem, port};

/// Guest `0x4746ac`: the address of the name of section `k` (its text starts 0x10 bytes into
/// the record).
#[port(0x4746ac, abi = "eax=k:u8 -> eax", check = 0x4670_d8a4, clobbers = "eflags")]
pub fn name_addr(_ctx: &mut Ctx, k: u8) -> u32 {
    IniSection::at(k as u32).addr + 0x10
}

/// Guest `0x4746c9`: the squared range of section `k`.
#[port(0x4746c9, abi = "eax=k:u8 -> eax", check = 0x4670_d8a4, clobbers = "eflags")]
pub fn range_sq(ctx: &mut Ctx, k: u8) -> u16 {
    IniSection::at(k as u32).range_sq(ctx)
}

/// Guest `0x4746e4`: the mana cost byte of section `k`. EAX keeps `23 * k` above the low byte,
/// as the original leaves it.
#[port(0x4746e4, abi = "eax=k:u8 -> eax", check = 0x4670_d8a4, clobbers = "eflags")]
pub fn mana_reg(ctx: &mut Ctx, k: u8) -> u32 {
    let hi = (k as u32 * 23) & !0xff;
    hi | IniSection::at(k as u32).mana(ctx) as u32
}

/// Guest `0x4746fe`: stores the three resource costs of section `k` as words: the patate cost
/// through `p_patate`, the roche cost through `p_roche`, the piece cost through `p_piece`, in
/// that order.
#[port(
    0x4746fe,
    abi = "eax=k:u8, edx=p_patate:u32, ebx=p_roche:u32, ecx=p_piece:u32",
    check = 0x2fe4_e24e,
    clobbers = "eax, edx, ebx, eflags"
)]
pub fn costs(ctx: &mut Ctx, k: u8, p_patate: u32, p_roche: u32, p_piece: u32) {
    let s = IniSection::at(k as u32);
    let v = s.cost_patate(ctx);
    ctx.wr16(p_patate, v);
    let v = s.cost_roche(ctx);
    ctx.wr16(p_roche, v);
    let v = s.cost_piece(ctx);
    ctx.wr16(p_piece, v);
}

/// Guest `0x474734`: the radius of section `k`.
#[port(0x474734, abi = "eax=k:u8 -> eax", check = 0x4670_d8a4, clobbers = "eflags")]
pub fn radius(ctx: &mut Ctx, k: u8) -> u16 {
    IniSection::at(k as u32).radius(ctx)
}

/// Guest `0x47474f`: the duration of section `k`.
#[port(0x47474f, abi = "eax=k:u8 -> eax", check = 0x4670_d8a4, clobbers = "eflags")]
pub fn duration(ctx: &mut Ctx, k: u8) -> u16 {
    IniSection::at(k as u32).duration(ctx)
}

/// Guest `0x47476a`: the learning value of section `k`.
#[port(0x47476a, abi = "eax=k:u8 -> eax", check = 0x4670_d8a4, clobbers = "eflags")]
pub fn learning(ctx: &mut Ctx, k: u8) -> u16 {
    IniSection::at(k as u32).learning(ctx)
}
