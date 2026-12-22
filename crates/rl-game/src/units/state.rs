//! Small operations on unit records (P3-005): facing steps, per-unit counters and a table lookup.
//! Offsets that no note names are plain numbers; roles are inferred from the callers.

use crate::layout::ranking::{RANK_CLAN_STRIDE, RANK_COPY};
use crate::layout::sprites::{CLAN_TYPE_BYTES, UNIT_PAIR_WORDS};
use crate::layout::units::{UNITS_PTR, Unit, UnitStats};
use crate::port::{Ctx, Mem, port};

/// The address of the record of unit `slot`.
fn rec(ctx: &Ctx, slot: u16) -> u32 {
    UNITS_PTR.get(ctx).wrapping_add(slot as u32 * Unit::STRIDE)
}

/// Address of the stats record of unit type `kind`.
fn stats(kind: u8) -> u32 {
    UnitStats::at(kind as u32).addr
}

/// One step of a facing change: when the step counter reaches the interval, the current facing
/// moves one place toward the target, the short way round (`modulus` places in the circle,
/// `half` the span that decides the way).
fn turn_step(ctx: &mut Ctx, r: u32, cur: u32, target: u32, counter: u32, modulus: u32, half: u32) {
    let (t, c) = (ctx.rd8(r + target) as u32, ctx.rd8(r + cur) as u32);
    if t == c {
        return;
    }
    let n = ctx.rd8(r + counter).wrapping_add(1);
    ctx.wr8(r + counter, n);
    if n != ctx.rd8(r + 0x93) {
        return;
    }
    let forward = (t > c && t - c < half) || (c > t && c - t > half);
    let new = if forward {
        (c % modulus + 1) as u8
    } else if c == 1 {
        modulus as u8
    } else {
        (c as u8).wrapping_sub(1)
    };
    ctx.wr8(r + cur, new);
    ctx.wr8(r + counter, 0);
}

/// Types 0xc and 0xf are the units that turn.
fn turns(kind: u8) -> bool {
    kind == 0xc || kind == 0xf
}

/// Guest `0x4484a7`: for a unit of type 0xc or 0xf, advances the 32-place facing at +0x94 one
/// place toward the target at +0xda once the counter at +0x96 reaches the interval at +0x93.
#[port(0x4484a7, abi = "eax=slot:u16", check = 0x73a9_6b0b, clobbers = "eax, eflags")]
pub fn turn_step_32(ctx: &mut Ctx, slot: u16) {
    let r = rec(ctx, slot);
    if turns(ctx.rd8(r + 1)) {
        turn_step(ctx, r, 0x94, 0xda, 0x96, 0x20, 0x10);
    }
}

/// Guest `0x448599`: for a unit of type 0xc or 0xf, derives the 32-place target facing at +0xda
/// from the 16-place one at +0x90, then advances the 16-place facing at +0x91 one place toward
/// +0x90 once the counter at +0x92 reaches the interval at +0x93.
#[port(0x448599, abi = "eax=slot:u16", check = 0x73a9_6b0b, clobbers = "eax, eflags")]
pub fn turn_step_16(ctx: &mut Ctx, slot: u16) {
    let r = rec(ctx, slot);
    if turns(ctx.rd8(r + 1)) {
        let v = ctx.rd8(r + 0x90).wrapping_sub(1).wrapping_mul(2).wrapping_add(1);
        ctx.wr8(r + 0xda, v);
    }
    if ctx.rd8(r + 0x90) != ctx.rd8(r + 0x91) {
        turn_step(ctx, r, 0x91, 0x90, 0x92, 0x10, 8);
    }
}

/// Guest `0x44f98a`: the byte for unit type `kind` in the table of clan `clan` at
/// [`CLAN_TYPE_BYTES`]. The upper bytes of EAX keep the table pointer.
#[port(0x44f98a, abi = "eax=clan:u8, edx=kind:u8 -> eax", check = 0x33f3_257a, clobbers = "eflags")]
pub fn clan_type_byte(ctx: &mut Ctx, clan: u8, kind: u8) -> u32 {
    let table = ctx.rd32(CLAN_TYPE_BYTES.get(ctx).wrapping_add(clan as u32 * 4));
    (table & !0xff) | ctx.rd8(table.wrapping_add(kind as u32)) as u32
}

/// Guest `0x44f9a6`: the top three bits of the byte at +0xaf of unit `slot`. The upper bytes of
/// EAX keep the unit table pointer.
#[port(0x44f9a6, abi = "eax=slot:u16 -> eax", check = 0x1fd0_6a96, clobbers = "eflags")]
pub fn unit_rank_class(ctx: &mut Ctx, slot: u16) -> u32 {
    let r = rec(ctx, slot);
    (UNITS_PTR.get(ctx) & !0xff) | (ctx.rd8(r + 0xaf) >> 5) as u32
}

/// Guest `0x44f9e0`: sets a per-unit field by `mode`: 1 and 4 store the stat at +0x2e of the unit's
/// type divided by 100 at +0xf8 (mode 4 doubles it for the types outside the class of
/// [`crate::units::kinds::class_a`]; mode 1 sets the byte at +0xf7 instead for that class);
/// 2 sets +0xf6 and 3 sets +0xf5 to 1. Other modes do nothing.
#[port(0x44f9e0, abi = "eax=slot:u16, edx=mode:u8", check = 0x347a_0490, clobbers = "eax, edx, eflags")]
pub fn set_mode_byte(ctx: &mut Ctx, slot: u16, mode: u8) {
    let r = rec(ctx, slot);
    match mode {
        1 | 4 => {
            let kind = ctx.rd8(r + 1);
            let class = crate::units::kinds::class_a(ctx, kind) != 0;
            if mode == 1 && class {
                ctx.wr8(r + 0xf7, 1);
                return;
            }
            let mut v = ctx.rd16(stats(kind) + 0x2e) as u32;
            if mode == 4 && !class {
                v *= 2;
            }
            ctx.wr8(r + 0xf8, (v / 100) as u8);
        }
        2 => ctx.wr8(r + 0xf6, 1),
        3 => ctx.wr8(r + 0xf5, 1),
        _ => {}
    }
}

/// Where the per-kind tables of [`step_offset`] sit: `(kind, table)`. Each table has x and y words
/// per entry.
pub(super) const OFFSET_TABLES: [(u8, u32); 9] = [
    (2, 0x496af0),
    (8, 0x496b10),
    (0xc, 0x496c50),
    (0xf, 0x496bd0),
    (0x12, 0x496b30),
    (0x15, 0x496b90),
    (0x16, 0x496bb0),
    (0x17, 0x496b50),
    (0x18, 0x496b70),
];

/// Guest `0x4511a5`: writes the offset (x word to `x_out`, y word to `y_out`) of a unit of type
/// `kind` facing `dir`: the entry of the type's table (a 16-direction table for types 0xc and 0xf,
/// indexed by `dir - 1`, otherwise `(dir - 1) / 2`). Types without a table leave 0, 0.
#[port(
    0x4511a5,
    abi = "eax=kind:u8, edx=dir:u8, ebx=x_out:u32, ecx=y_out:u32",
    check = 0xc4f3_d3c4,
    clobbers = "eax, edx, eflags"
)]
pub fn step_offset(ctx: &mut Ctx, kind: u8, dir: u8, x_out: u32, y_out: u32) {
    ctx.wr16(x_out, 0);
    ctx.wr16(y_out, 0);
    let Some(&(_, table)) = OFFSET_TABLES.iter().find(|t| t.0 == kind) else { return };
    let idx = if matches!(kind, 0xc | 0xf) {
        dir.wrapping_sub(1) as u32
    } else {
        // `(dir - 1) / 2` rounding toward zero, as the original's signed halving does.
        (((dir as i32 - 1) / 2) as u8) as u32
    };
    let e = table + idx * 4;
    let (x, y) = (ctx.rd16(e), ctx.rd16(e + 2));
    let v = ctx.rd16(x_out).wrapping_add(x);
    ctx.wr16(x_out, v);
    let v = ctx.rd16(y_out).wrapping_add(y);
    ctx.wr16(y_out, v);
}

/// Guest `0x4530fd`: clears the word at +0x74 of unit `slot` and copies the word at +0x76 to +4.
#[port(0x4530fd, abi = "eax=slot:u16", check = 0x1fd0_6a96, clobbers = "eax, eflags")]
pub fn commit_word_76(ctx: &mut Ctx, slot: u16) {
    let r = rec(ctx, slot);
    ctx.wr16(r + 0x74, 0);
    let v = ctx.rd16(r + 0x76);
    ctx.wr16(r + 4, v);
}

/// Guest `0x453129`: stores the action state (+2) at +0xa0 and the word at +0x7e at +0xa2 of unit
/// `slot`.
#[port(0x453129, abi = "eax=slot:u16", check = 0x1fd0_6a96, clobbers = "eax, eflags")]
pub fn save_state(ctx: &mut Ctx, slot: u16) {
    let r = rec(ctx, slot);
    let s = ctx.rd8(r + 2) as u16;
    ctx.wr16(r + 0xa0, s);
    let v = ctx.rd16(r + 0x7e);
    ctx.wr16(r + 0xa2, v);
}

/// The register of `0x453d7d`: AL is 0 for `b` 0xa or 0x11, and for 0x10 unless `a` is 2 or 8;
/// otherwise 1. The rest of EAX is kept.
fn compat_reg(eax: u32, b: u8) -> u32 {
    let a = eax as u8;
    let v = match b {
        0x11 | 0xa => 0,
        0x10 => (a == 2 || a == 8) as u32,
        _ => 1,
    };
    (eax & !0xff) | v
}

/// Guest `0x453d7d`: whether unit type `a` is allowed for `b` (0 for `b` 0xa or 0x11; for 0x10 only
/// `a` 2 or 8). The answer is in AL, the rest of EAX is kept.
#[port(0x453d7d, abi = "eax=a:u32, edx=b:u8 -> eax", check = 0x7365_7bf8, clobbers = "edx, eflags")]
pub fn type_compat_reg(_ctx: &mut Ctx, a: u32, b: u8) -> u32 {
    compat_reg(a, b)
}

/// The word at `[a][b]` of the 26 by 26 table at [`UNIT_PAIR_WORDS`] (guest `0x456d92`).
#[port(0x456d92, abi = "eax=a:u8, edx=b:u8 -> eax", check = 0x1758_9085, clobbers = "edx, eflags")]
pub fn pair_word(ctx: &mut Ctx, a: u8, b: u8) -> u16 {
    ctx.rd16(UNIT_PAIR_WORDS + a as u32 * 52 + b as u32 * 2)
}

/// Guest `0x4570f4`: sets the 16-place facing bytes +0x90 and +0x91 of unit `slot` to `facing`.
#[port(0x4570f4, abi = "eax=slot:u16, edx=facing:u8", check = 0x48d3_31d9, clobbers = "eax, edx, eflags")]
pub fn set_facing(ctx: &mut Ctx, slot: u16, facing: u8) {
    let r = rec(ctx, slot);
    ctx.wr8(r + 0x90, facing);
    ctx.wr8(r + 0x91, facing);
}

/// Guest `0x457122`: adds `delta` to the word at +0x9a of unit `slot`; if that exceeds the type's
/// limit (the stats word at +8) the word is set to the limit. EAX is 1 in AL when it was capped, 0
/// otherwise, and keeps the high byte of the limit in AH.
#[port(0x457122, abi = "eax=slot:u16, edx=delta:u32 -> eax", check = 0x0d89_b0c3, clobbers = "edx, eflags")]
pub fn add_word_9a_capped(ctx: &mut Ctx, slot: u16, delta: u32) -> u32 {
    let r = rec(ctx, slot);
    let sum = ctx.rd16(r + 0x9a).wrapping_add(delta as u16);
    ctx.wr16(r + 0x9a, sum);
    let max = ctx.rd16(stats(ctx.rd8(r + 1)) + 8);
    if max < sum {
        ctx.wr16(r + 0x9a, max);
        (max as u32 & 0xff00) | 1
    } else {
        max as u32 & 0xff00
    }
}

/// Guest `0x45718a`: the word at +0x9a of unit `slot`. The upper half of EAX keeps the unit table
/// pointer.
#[port(0x45718a, abi = "eax=slot:u16 -> eax", check = 0x1fd0_6a96, clobbers = "eflags")]
pub fn word_9a(ctx: &mut Ctx, slot: u16) -> u32 {
    let r = rec(ctx, slot);
    (UNITS_PTR.get(ctx) & 0xffff_0000) | ctx.rd16(r + 0x9a) as u32
}

/// Guest `0x4571ae`: sets the word at +0x9a of unit `slot`.
#[port(0x4571ae, abi = "eax=slot:u16, edx=value:u16", check = 0xf5eb_54b6, clobbers = "eax, edx, eflags")]
pub fn set_word_9a(ctx: &mut Ctx, slot: u16, value: u16) {
    let r = rec(ctx, slot);
    ctx.wr16(r + 0x9a, value);
}

/// Guest `0x4571d4`: turns unit `slot` into a unit of type 9 with its timing and counter fields
/// preset and the word block at +0xa..+0x6a cleared, then caps the word at +0x9a at the type's
/// limit.
#[port(0x4571d4, abi = "eax=slot:u16", check = 0x8d3e_27b1, clobbers = "eax, eflags")]
pub fn init_type_9(ctx: &mut Ctx, slot: u16) {
    let r = rec(ctx, slot);
    for (off, v) in
        [(1, 9), (0x93, 1), (0x98, 2), (0xa7, 2), (0xa8, 4), (0xa5, 8), (0x9d, 0xff), (0xac, 3), (0xad, 3), (0x99, 0)]
    {
        ctx.wr8(r + off, v);
    }
    ctx.wr8(r + 0xbb, 5);
    ctx.wr16(r + 0xa, 0);
    ctx.wr16(r + 0x70, 0);
    ctx.wr16(r + 0xe, 0);
    ctx.wr16(r + 0xc, 0);
    for i in 0..0x1e {
        ctx.wr16(r + 0x10 + i * 2, 0);
        ctx.wr8(r + 0x4c + i, 0);
    }
    ctx.wr16(r + 0xc, 0);
    let max = ctx.rd16(stats(ctx.rd8(r + 1)) + 8);
    if max < ctx.rd16(r + 0x9a) {
        ctx.wr16(r + 0x9a, max);
    }
}

/// The result of `0x457e0c` in EAX: the index of the first free unit slot (state 0) in its upper
/// bytes, and in AL whether one exists below 0x320.
fn free_slot_reg(ctx: &Ctx) -> u32 {
    let base = UNITS_PTR.get(ctx);
    let mut n = 0u32;
    while n < 0x320 && ctx.rd8(base.wrapping_add(n * Unit::STRIDE + 2)) != 0 {
        n += 1;
    }
    (n & !0xff) | (n != 0x320) as u32
}

/// Guest `0x457e0c`: whether a unit slot below 0x320 is free (its state byte is 0). EAX keeps the
/// index found in the bits above AL.
#[port(0x457e0c, abi = "-> eax", check = 0xbf81_8779, clobbers = "eflags")]
pub fn has_free_slot(ctx: &mut Ctx) -> u32 {
    free_slot_reg(ctx)
}

/// Guest `0x44ff7f`: sets bit `bit` of the byte at +0xdc of unit `slot` and stores the duration
/// of INI section `bit` ([`crate::sections::duration`]) in the dword at +0xe0 + `bit` * 4.
#[port(0x44ff7f, frame = 0xc, abi = "eax=slot:u16, edx=bit:u8", check = 0xdae9_5e1d, clobbers = "eax, edx, eflags")]
pub fn start_timer(ctx: &mut Ctx, slot: u16, bit: u8) {
    let r = rec(ctx, slot);
    crate::misc::bits::set_bit(ctx, r + 0xdc, bit, 1);
    let d = crate::sections::duration(ctx, bit);
    ctx.wr32(r + 0xe0 + bit as u32 * 4, d as u32);
}

/// Guest `0x44fe42`: when the head entry of the rank copy of the owner of unit `slot`
/// ([`RANK_COPY`]) has a nonzero rank and is for the unit's type, gives the unit that rank (+0xaf),
/// sets its mode byte from the top three bits ([`set_mode_byte`]) and pops the entry: the four
/// later entries move up and the last becomes type 0xff, rank 0.
#[port(0x44fe42, abi = "eax=slot:u16", check = 0x4cba_fbf6, clobbers = "eax, eflags")]
pub fn take_rank(ctx: &mut Ctx, slot: u16) {
    let r = rec(ctx, slot);
    let base = RANK_COPY + ctx.rd8(r) as u32 * RANK_CLAN_STRIDE;
    let rank = ctx.rd8(base + 1);
    if rank == 0 || ctx.rd8(base) != ctx.rd8(r + 1) {
        return;
    }
    ctx.wr8(r + 0xaf, rank);
    let r = rec(ctx, slot);
    let v = ctx.rd8(r + 0xaf) >> 5;
    set_mode_byte(ctx, slot, v);
    for i in 0..4 {
        let e = RANK_COPY + ctx.rd8(r) as u32 * RANK_CLAN_STRIDE + i * 2;
        let b = ctx.rd8(e + 3);
        ctx.wr8(e + 1, b);
        let e = RANK_COPY + ctx.rd8(r) as u32 * RANK_CLAN_STRIDE + i * 2;
        let b = ctx.rd8(e + 2);
        ctx.wr8(e, b);
    }
    let base = RANK_COPY + ctx.rd8(r) as u32 * RANK_CLAN_STRIDE;
    ctx.wr8(base + 9, 0);
    ctx.wr8(base + 8, 0xff);
}
