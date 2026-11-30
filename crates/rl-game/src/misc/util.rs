//! Small utilities: squared distances, the line length, the LZ decompressor and two table
//! helpers.

use crate::layout::map::{SCROLL_X, SCROLL_Y};
use crate::layout::misc::*;
use crate::layout::objectives::Zone;
use crate::port::{Ctx, Mem, port};

/// Guest `0x478a04`: a loop that counts to 8 and does nothing else.
#[port(0x478a04, abi = "", check = 0x636d_ad3f, clobbers = "eax, eflags")]
pub fn idle_loop(_ctx: &mut Ctx) {}

/// Guest `0x478a18`: the length of the string at `s` up to a NUL or a line feed. The index
/// wraps at 16 bits when it addresses the bytes.
#[port(0x478a18, abi = "eax=s:u32 -> eax", check = 0xbd3c_9d4f, clobbers = "eflags")]
pub fn line_len(ctx: &mut Ctx, s: u32) -> u32 {
    let mut i = 0u32;
    loop {
        let b = ctx.rd8(s.wrapping_add(i & 0xffff));
        if b == 0 || b == 0xa {
            return i;
        }
        i = i.wrapping_add(1);
    }
}

/// Guest `0x478a3b`: entry `index` of the dword table at [`DWORD_TABLE_PTR`].
#[port(0x478a3b, abi = "eax=index:u16 -> eax", check = 0xbdd7_c8d9, clobbers = "eflags")]
pub fn dword_table_get(ctx: &mut Ctx, index: u16) -> u32 {
    let base = DWORD_TABLE_PTR.get(ctx);
    ctx.rd32(base.wrapping_add(index as u32 * 4))
}

/// Guest `0x47954c`: `a * a + b * b` (32 bits).
#[port(0x47954c, abi = "eax=a:u32, edx=b:u32 -> eax", check = 0xed0b_4ade, clobbers = "edx, eflags")]
pub fn sum_of_squares(_ctx: &mut Ctx, a: u32, b: u32) -> u32 {
    a.wrapping_mul(a).wrapping_add(b.wrapping_mul(b))
}

/// Guest `0x479555`: the squared distance between the points (`ax`, `dx`) and (`bx`, `cx`).
#[port(
    0x479555,
    abi = "eax=ax:u16, edx=dx:u16, ebx=bx:u16, ecx=cx:u16 -> eax",
    check = 0x1d92_6f4c,
    clobbers = "edx, ebx, eflags"
)]
pub fn dist_sq(_ctx: &mut Ctx, ax: u16, dx: u16, bx: u16, cx: u16) -> u32 {
    let d = |a: u16, b: u16| (a.abs_diff(b) as u32).wrapping_mul(a.abs_diff(b) as u32);
    d(ax, bx).wrapping_add(d(dx, cx))
}

/// Guest `0x4795af`: the squared distance between the three-byte points at `a` and `b`.
#[port(0x4795af, abi = "eax=a:u32, edx=b:u32 -> eax", check = 0x6d3c_135e, clobbers = "edx, eflags")]
pub fn dist_sq_3d(ctx: &mut Ctx, a: u32, b: u32) -> u32 {
    let mut sum = 0u32;
    for i in 0..3 {
        let (p, q) = (ctx.rd8(a.wrapping_add(i)), ctx.rd8(b.wrapping_add(i)));
        let d = p.abs_diff(q) as u32;
        sum = sum.wrapping_add(d * d);
    }
    sum
}

/// Guest `0x47947f`: decompresses `len` bytes at `src` to `dst` (LZSS: a flag byte per eight
/// items, a set bit is a literal byte, a clear bit a two-byte reference into a 4096-byte ring
/// of [`LZ_RING`] that starts as spaces, 3 to 18 bytes long) and returns the number of bytes
/// written. A reference at the very end reads two bytes although only one is left.
#[port(
    0x47947f,
    abi = "stack0=src:u32, stack1=dst:u32, stack2=len:u32 -> eax",
    pop = 0,
    check = 0xbef0_41a4,
    clobbers = "eflags"
)]
pub fn lz_decompress(ctx: &mut Ctx, src: u32, dst: u32, len: u32) -> u32 {
    for i in 0..0xfee {
        ctx.wr8(LZ_RING + i, 0x20);
    }
    let (mut s, mut d, mut left) = (src, dst, len);
    let mut ring_pos = 0xfeeu32;
    let mut flags = 0u32;
    loop {
        flags >>= 1;
        if flags & 0x100 == 0 {
            if left == 0 {
                break;
            }
            flags = 0xff00 | ctx.rd8(s) as u32;
            s = s.wrapping_add(1);
            left -= 1;
        }
        if left == 0 {
            break;
        }
        if flags & 1 != 0 {
            let b = ctx.rd8(s);
            left -= 1;
            ctx.wr8(LZ_RING + ring_pos, b);
            s = s.wrapping_add(1);
            ctx.wr8(d, b);
            ring_pos = (ring_pos + 1) & 0xfff;
            d = d.wrapping_add(1);
        } else {
            let w = ctx.rd16(s) as u32;
            left = left.wrapping_sub(2);
            s = s.wrapping_add(2);
            let mut n = ((w >> 8) & 0xf) + 2;
            let mut from = (w & 0xff) | ((w >> 12) << 8);
            loop {
                let b = ctx.rd8(LZ_RING + from);
                ctx.wr8(LZ_RING + ring_pos, b);
                from = (from + 1) & 0xfff;
                ring_pos = (ring_pos + 1) & 0xfff;
                ctx.wr8(d, b);
                d = d.wrapping_add(1);
                if n == 0 {
                    break;
                }
                n -= 1;
            }
        }
    }
    d.wrapping_sub(dst)
}

/// Guest `0x479c50`: fills slot `index` ([`Slot`]) with `a`, `b`, `c` and `d` (each as a
/// 16-bit value) and raises [`SLOT_MAX`] to `index` when that is higher.
#[port(
    0x479c50,
    abi = "eax=index:u16, edx=a:u16, ebx=b:u16, ecx=c:u16, stack0=d:u16",
    check = 0xba40_cb4e,
    clobbers = "eax, edx, eflags"
)]
pub fn set_slot(ctx: &mut Ctx, index: u16, a: u16, b: u16, c: u16, d: u16) {
    let slot = Slot::at(index as u32);
    slot.set_a(ctx, a as u32);
    slot.set_b(ctx, b as u32);
    slot.set_c(ctx, c as u32);
    slot.set_d(ctx, d as u32);
    if SLOT_MAX.get(ctx) < index {
        SLOT_MAX.set(ctx, index);
    }
}

/// Guest `0x479c9e`: the range of slots ([`Slot`]) that [`slot_at_scroll`] searches.
#[port(0x479c9e, abi = "eax=first:u16, edx=last:u16", check = 0xd8b7_d058)]
pub fn set_slot_range(ctx: &mut Ctx, first: u16, last: u16) {
    SLOT_FIRST.set(ctx, first);
    SLOT_LAST.set(ctx, last);
}

/// Guest `0x479cac`: the first slot from [`SLOT_FIRST`] to [`SLOT_LAST`] whose rectangle
/// (`a`, `b`)-(`c`, `d`), inclusive and signed, holds the scroll position; 0 when none. The
/// index is counted in EDX on top of the caller's upper word (`edx`), which the result keeps.
#[port(0x479cac, abi = "edx=edx:u32 -> eax", check = 0xddc2_d2e7, clobbers = "eflags")]
pub fn slot_at_scroll(ctx: &mut Ctx, edx: u32) -> u32 {
    let mut i = (edx & 0xffff_0000) | SLOT_FIRST.get(ctx) as u32;
    while i as u16 <= SLOT_LAST.get(ctx) {
        let s = Slot::at(i & 0xffff);
        let x = SCROLL_X.get(ctx) as i32;
        let y = SCROLL_Y.get(ctx) as i32;
        if x >= s.a(ctx) as i32 && y >= s.b(ctx) as i32 && x <= s.c(ctx) as i32 && y <= s.d(ctx) as i32 {
            return i;
        }
        i = i.wrapping_add(1);
    }
    0
}

/// Guest `0x47bf66`: the first zone ([`Zone`], 0 to 399 but never 255) that holds the cell
/// `tile` (`y << 8 | x`), or 0xff.
#[port(0x47bf66, abi = "eax=tile:u16 -> eax", check = 0xb755_80f5, clobbers = "eflags")]
pub fn zone_at(ctx: &mut Ctx, tile: u16) -> u32 {
    let x = tile & 0xff;
    let y = tile >> 8;
    for i in 0..400u32 {
        if i == 0xff {
            continue;
        }
        let z = Zone::at(i);
        if x >= z.x1(ctx) && x <= z.x2(ctx) && y >= z.y1(ctx) && y <= z.y2(ctx) {
            return i;
        }
    }
    0xff
}

/// Guest `0x47c114`: the top-left cell of zone `zone` as `y1 << 8 | x1`, added to the upper
/// word of `zone * 5`.
#[port(0x47c114, abi = "eax=zone:u16 -> eax", check = 0x1fd0_6a96, clobbers = "eflags")]
pub fn zone_origin(ctx: &mut Ctx, zone: u16) -> u32 {
    let z = Zone::at(zone as u32);
    let y1 = z.y1(ctx) as u32;
    let x1 = z.x1(ctx) as u32;
    (((zone as u32 * 5) & 0xffff_0000) | x1).wrapping_add(y1 << 8)
}

/// Guest `0x47c7ca`: moves [`SCROLL_LIST_POS`] by 0x12 down (`dir` < 0, unless it is 0) or up
/// (`dir` > 0, while the new value stays below [`SCROLL_LIST_END`]); [`SCROLL_LIST_MOVED`] says
/// whether it moved.
#[port(0x47c7ca, abi = "eax=dir:i8", check = 0x382a_82f4, clobbers = "eax, eflags")]
pub fn scroll_list(ctx: &mut Ctx, dir: i8) {
    SCROLL_LIST_MOVED.set(ctx, 0);
    let pos = SCROLL_LIST_POS.get(ctx);
    if dir < 0 {
        if pos != 0 {
            SCROLL_LIST_MOVED.set(ctx, 1);
            SCROLL_LIST_POS.set(ctx, pos.wrapping_sub(0x12));
        }
    } else if dir > 0 && (pos as i32 + 0x12) < SCROLL_LIST_END.get(ctx) as i32 {
        SCROLL_LIST_MOVED.set(ctx, 1);
        SCROLL_LIST_POS.set(ctx, pos.wrapping_add(0x12));
    }
}
