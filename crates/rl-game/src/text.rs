//! Double-byte text: the glyph offset tables of the Korean and Japanese fonts, and the IME
//! switch.
//!
//! A character code holds the lead byte in its low byte and the trail byte above it (0 for a
//! single-byte character). A font starts with a table of dword offsets from its own start.

use crate::port::{Ctx, Mem, Regs, port};

/// The glyph of the font at `font` for table index `index`: `font` plus the offset stored there.
fn glyph<M: Mem + ?Sized>(m: &M, font: u32, index: u32) -> u32 {
    font.wrapping_add(m.rd32((index << 2).wrapping_add(font)))
}

/// Guest `0x47cd08`: the glyph of `code` in a KS C 5601 (Korean) font at `font`. Single bytes
/// index the table directly; pairs are rows of 94 from index 0x80 (lead bytes 0xb0-0xc8, then
/// 0xca on).
#[port(
    0x47cd08,
    abi = "ecx=code:u32, esi=font:u32 -> esi",
    check = 0xd4e2_fc21,
    clobbers = "eax, edx, ebx, ecx, eflags"
)]
pub fn glyph_korean(ctx: &mut Ctx, code: u32, font: u32) -> u32 {
    let index = if code & 0xff00 == 0 {
        code
    } else {
        let lead = (code & 0xff) as i32;
        let trail = (code & 0xffff) >> 8;
        let row = if lead <= 0xc8 { lead - 0xb0 } else { lead - 0xca + 0x19 };
        (0x5e_u32.wrapping_mul(row as u32)).wrapping_add(trail.wrapping_sub(0xa1)).wrapping_add(0x80)
    };
    glyph(ctx, font, index)
}

/// Guest `0x47ce1c`: the glyph of `code` in a Shift-JIS (Japanese) font at `font`. Bytes from
/// 0x80 drop the gap 0x80-0x9f (half-width kana follow ASCII); pairs are rows of 188 from index
/// 0xc0 (lead bytes 0x81-0x9f, 0xe0-0xef, then 0xfa on; trail bytes skip 0x7f).
#[port(
    0x47ce1c,
    abi = "ecx=code:u32, esi=font:u32 -> esi",
    check = 0xc0e2_dca5,
    clobbers = "eax, edx, ebx, ecx, eflags"
)]
pub fn glyph_japanese(ctx: &mut Ctx, code: u32, font: u32) -> u32 {
    let index = if code & 0xff00 == 0 {
        if code >= 0x80 { code.wrapping_sub(0xa0).wrapping_add(0x80) } else { code }
    } else {
        let lead = (code & 0xff) as i32;
        let trail = ((code & 0xffff) >> 8) as i32;
        let row = if lead <= 0x9f {
            lead - 0x81
        } else if lead <= 0xef {
            lead - 0xe0 + 0x1f
        } else {
            lead - 0xfa + 0x2f
        };
        let col = if trail <= 0x7e { trail - 0x40 } else { trail - 0x80 + 0x3f };
        (0xbc_u32.wrapping_mul(row as u32)).wrapping_add(col as u32).wrapping_add(0xc0)
    };
    glyph(ctx, font, index)
}

/// `"WINNLS32.DLL"` and `"WINNLS32EnableIME"` in the exe's data.
const WINNLS32_DLL: u32 = 0x494f08;
const ENABLE_IME: u32 = 0x494f15;

/// Guest `0x47cf6c`: turns the IME off through `WINNLS32EnableIME(0, 0)` from `WINNLS32.DLL`
/// (loaded with critical-error boxes off). AL is 1 when it was called, else 0; the rest of EAX
/// is what the last import returned (`SetErrorMode`, or `FreeLibrary` after the call, or 0 when
/// the export is missing). The host never loads a DLL, so this always answers 0.
#[port(0x47cf6c, abi = "-> eax", check = 0xee6a_1926, clobbers = "eflags")]
pub fn disable_ime(ctx: &mut Ctx) -> u32 {
    let mode = ctx.host().win32.set_error_mode(0x8000);
    let name = ctx.host_cstr(WINNLS32_DLL);
    let module = ctx.host().win32.load_library(&name);
    let r = ctx.host().win32.set_error_mode(mode);
    if module <= 0x1f {
        return r & !0xff;
    }
    let name = ctx.host_cstr(ENABLE_IME);
    let proc = ctx.host().win32.get_proc_address(module, &name);
    if proc == 0 {
        return 0;
    }
    // A stdcall export with two arguments; reached only if a host ever returns a guest address.
    ctx.call(proc, Regs::default(), &[0, 0]);
    let r = ctx.host().win32.free_library(module);
    (r & !0xff) | 1
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::port::testing::FlatBackend;

    const FONT: u32 = 0x60_0000;

    #[test]
    fn glyph_tables() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        let set = |ctx: &mut Ctx, index: u32| ctx.wr32(FONT + index * 4, index * 0x10);
        for i in [
            0x41,
            0x80,
            0x80 + 0x5e + 1,
            0x80 + 0x19 * 0x5e,
            0xc0,
            0xc0 + 0xbc + 0x3f,
            0xc0 + 0x1f * 0xbc,
            0xc0 + 0x2f * 0xbc + 1,
        ] {
            set(&mut ctx, i);
        }
        let k = |ctx: &mut Ctx, code: u32| glyph_korean(ctx, code, FONT) - FONT;
        assert_eq!(k(&mut ctx, 0x41), 0x410);
        assert_eq!(k(&mut ctx, 0xa1b0), 0x800);
        assert_eq!(k(&mut ctx, 0xa2b1), (0x80 + 0x5e + 1) * 0x10);
        assert_eq!(k(&mut ctx, 0xa1ca), (0x80 + 0x19 * 0x5e) * 0x10);
        let j = |ctx: &mut Ctx, code: u32| glyph_japanese(ctx, code, FONT) - FONT;
        assert_eq!(j(&mut ctx, 0x41), 0x410);
        assert_eq!(j(&mut ctx, 0xa0), 0x800);
        assert_eq!(j(&mut ctx, 0xe0), 0xc00);
        assert_eq!(j(&mut ctx, 0x4081), 0xc00);
        assert_eq!(j(&mut ctx, 0x8082), (0xc0 + 0xbc + 0x3f) * 0x10);
        assert_eq!(j(&mut ctx, 0x40e0), (0xc0 + 0x1f * 0xbc) * 0x10);
        assert_eq!(j(&mut ctx, 0x41fa), (0xc0 + 0x2f * 0xbc + 1) * 0x10);
    }

    #[test]
    fn ime_needs_a_dll() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        assert_eq!(disable_ime(&mut ctx), 0);
    }
}
