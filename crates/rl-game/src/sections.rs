//! The INI section records ([`crate::layout::sections::IniSection`]): five records of 46 bytes,
//! read by these accessors and filled by the loader [`load_ini`] (`0x474785`).

use crate::layout::sections::IniSection;
use crate::layout::units::{DAMAGE_WEAPON_1D, DAMAGE_WEAPON_1E};
use crate::port::{Ctx, Mem, port};

/// The path of `RISING.INI` the start-up built (`0x508f94`).
const RISING_INI: u32 = 0x508f94;
/// The `DIVERS` section and its two damage keys (`DEGAT_NOVA_PETITE`, `DEGAT_NOVA_GRANDE`), the
/// section and key strings of the loader's two first reads.
const SECTION_DIVERS_PETITE: u32 = 0x494cd6;
const KEY_NOVA_PETITE: u32 = 0x494cc4;
const SECTION_DIVERS_GRANDE: u32 = 0x494cef;
const KEY_NOVA_GRANDE: u32 = 0x494cdd;
/// The keys of a section, in the loader's order.
const KEY_RAYON: u32 = 0x494cf6;
const KEY_DUREE: u32 = 0x494cfc;
const KEY_PORTEE: u32 = 0x494d02;
const KEY_APPRENTISSAGE: u32 = 0x494d09;
const KEY_COUTMANA: u32 = 0x494d17;
const KEY_COUTPATATE: u32 = 0x494d20;
const KEY_COUTROCHE: u32 = 0x494d2b;
const KEY_COUTPIECE: u32 = 0x494d35;
/// The empty key the loader reads last, with the section name as default and buffer.
const KEY_EMPTY: u32 = 0x494d3f;
/// Size of the buffer the name is read into (30 bytes).
const NAME_CAPACITY: u32 = 0x1e;

/// `GetPrivateProfileIntA(section, key, default, file)` with the key at guest address `key`.
fn ini_int(ctx: &mut Ctx, file: &str, section: &str, key: u32, default: u32) -> u32 {
    let key = ctx.host_cstr(key);
    ctx.host().win32.get_private_profile_int(section, &key, default, file)
}

/// Reads a key of a section with the word at `at` as its default, the way the loader does.
fn ini_word(ctx: &mut Ctx, file: &str, section: &str, key: u32, at: u32) -> u32 {
    let default = ctx.rd16(at) as u32;
    ini_int(ctx, file, section, key, default)
}

/// Guest `0x474785`: loads `RISING.INI`. The damage words of attacks 0x1d and 0x1e (`[DIVERS]`,
/// defaults 0x32 and 0x5a) go to `0x49716c` and `0x49716e`. Then each of the five section records
/// (named by its text at +0x10) takes its values, read with the current word as the default: the
/// radius (+0), duration (+2), the range (+0xe, stored squared as a word), learning (+4), the mana
/// cost (+0xc, read from its byte but stored as a word, which also writes +0xd), then the costs
/// patate (+8), roche (+6) and piece (+0xa). Last, the record's name is read again from the empty
/// key of its section, the name as default and buffer, 30 bytes at most.
#[port(0x474785, frame = 0x24, abi = "", check = 0x9631_588b, clobbers = "eax, eflags")]
pub fn load_ini(ctx: &mut Ctx) {
    let file = ctx.host_cstr(RISING_INI);
    let divers = ctx.host_cstr(SECTION_DIVERS_PETITE);
    let v = ini_int(ctx, &file, &divers, KEY_NOVA_PETITE, 0x32);
    ctx.wr16(DAMAGE_WEAPON_1D.addr, v as u16);
    let divers = ctx.host_cstr(SECTION_DIVERS_GRANDE);
    let v = ini_int(ctx, &file, &divers, KEY_NOVA_GRANDE, 0x5a);
    ctx.wr16(DAMAGE_WEAPON_1E.addr, v as u16);
    for k in 0..5u32 {
        let r = IniSection::at(k).addr;
        let name = ctx.host_cstr(r + 0x10);
        let v = ini_word(ctx, &file, &name, KEY_RAYON, r);
        ctx.wr16(r, v as u16);
        let v = ini_word(ctx, &file, &name, KEY_DUREE, r + 2);
        ctx.wr16(r + 2, v as u16);
        let v = ini_word(ctx, &file, &name, KEY_PORTEE, r + 0xe);
        ctx.wr16(r + 0xe, (v as u16).wrapping_mul(v as u16));
        let v = ini_word(ctx, &file, &name, KEY_APPRENTISSAGE, r + 4);
        ctx.wr16(r + 4, v as u16);
        let default = ctx.rd8(r + 0xc) as u32;
        let v = ini_int(ctx, &file, &name, KEY_COUTMANA, default);
        ctx.wr16(r + 0xc, v as u16);
        let v = ini_word(ctx, &file, &name, KEY_COUTPATATE, r + 8);
        ctx.wr16(r + 8, v as u16);
        let v = ini_word(ctx, &file, &name, KEY_COUTROCHE, r + 6);
        ctx.wr16(r + 6, v as u16);
        let v = ini_word(ctx, &file, &name, KEY_COUTPIECE, r + 0xa);
        ctx.wr16(r + 0xa, v as u16);
        let empty = ctx.host_cstr(KEY_EMPTY);
        let (_, text) = ctx.host().win32.get_private_profile_string(&name, &empty, &name, NAME_CAPACITY, &file);
        ctx.host_wr_bytes(r + 0x10, &text);
    }
}

/// A field of section `k`. The original does not check it. The records after the sixth are other tables: 6 to 13
/// are in the grudge events, which a struct owns.
fn field<T>(ctx: &mut Ctx, k: u8, read: impl FnOnce(&Ctx, IniSection) -> T) -> T {
    let s = IniSection::at(k as u32);
    if k < 6 { read(ctx, s) } else { ctx.with_memory(|ctx| read(ctx, s)) }
}

/// Guest `0x4746ac`: the address of the name of section `k` (its text starts 0x10 bytes into
/// the record).
#[port(0x4746ac, abi = "eax=k:u8 -> eax", check = 0x4670_d8a4, clobbers = "eflags")]
pub fn name_addr(_ctx: &mut Ctx, k: u8) -> u32 {
    IniSection::at(k as u32).addr + 0x10
}

/// Guest `0x4746c9`: the squared range of section `k`.
#[port(0x4746c9, abi = "eax=k:u8 -> eax", check = 0x4670_d8a4, clobbers = "eflags")]
pub fn range_sq(ctx: &mut Ctx, k: u8) -> u16 {
    field(ctx, k, |ctx, s| s.range_sq(ctx))
}

/// Guest `0x4746e4`: the mana cost byte of section `k`. EAX keeps `23 * k` above the low byte,
/// as the original leaves it.
#[port(0x4746e4, abi = "eax=k:u8 -> eax", check = 0x4670_d8a4, clobbers = "eflags")]
pub fn mana_reg(ctx: &mut Ctx, k: u8) -> u32 {
    let hi = (k as u32 * 23) & !0xff;
    hi | field(ctx, k, |ctx, s| s.mana(ctx)) as u32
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
    let v = field(ctx, k, |ctx, s| s.cost_patate(ctx));
    ctx.wr16(p_patate, v);
    let v = field(ctx, k, |ctx, s| s.cost_roche(ctx));
    ctx.wr16(p_roche, v);
    let v = field(ctx, k, |ctx, s| s.cost_piece(ctx));
    ctx.wr16(p_piece, v);
}

/// Guest `0x474734`: the radius of section `k`.
#[port(0x474734, abi = "eax=k:u8 -> eax", check = 0x4670_d8a4, clobbers = "eflags")]
pub fn radius(ctx: &mut Ctx, k: u8) -> u16 {
    field(ctx, k, |ctx, s| s.radius(ctx))
}

/// Guest `0x47474f`: the duration of section `k`.
#[port(0x47474f, abi = "eax=k:u8 -> eax", check = 0x4670_d8a4, clobbers = "eflags")]
pub fn duration(ctx: &mut Ctx, k: u8) -> u16 {
    field(ctx, k, |ctx, s| s.duration(ctx))
}

/// Guest `0x47476a`: the learning value of section `k`.
#[port(0x47476a, abi = "eax=k:u8 -> eax", check = 0x4670_d8a4, clobbers = "eflags")]
pub fn learning(ctx: &mut Ctx, k: u8) -> u16 {
    field(ctx, k, |ctx, s| s.learning(ctx))
}

#[cfg(test)]
mod tests;
