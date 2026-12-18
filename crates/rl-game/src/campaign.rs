//! Campaign progress.

use crate::layout::CAMPAIGN_MISSION;
use crate::layout::misc::*;
use crate::layout::objectives::{OBJECTIVE_GFX, RIVALS_IN_ZONE};
use crate::port::{Ctx, Mem, port};
use rl_mem::x86::flags;

/// The current campaign mission ([`CAMPAIGN_MISSION`]), zero-extended into AX. The original
/// clears AH with `xor ah, ah`, so the flags are those of a zero byte result.
#[port(0x46c11a, abi = "-> ax, flags", check = 0x481c_9584)]
pub fn mission(ctx: &mut Ctx) -> (u16, u32) {
    (CAMPAIGN_MISSION.get(ctx) as u16, flags::logic(0, 8))
}

/// Guest `0x46c084`: sets the campaign mission to 1.
#[port(0x46c084, abi = "", check = 0x4dbf_9874)]
pub fn start_campaign(ctx: &mut Ctx) {
    CAMPAIGN_MISSION.set(ctx, 1);
}

/// Guest `0x46b2f7`: the address of the name of save slot `slot` (0x20 bytes per slot).
#[port(0x46b2f7, abi = "eax=slot:u8 -> eax", check = 0xe2f0_abc1, clobbers = "eflags")]
pub fn slot_name(_ctx: &mut Ctx, slot: u8) -> u32 {
    SLOT_NAMES + slot as u32 * SLOT_NAME_STRIDE
}

/// Guest `0x46b305`: how many save slots there are, in AL.
#[port(0x46b305, abi = "-> al", check = 0xe9a1_277c)]
pub fn slot_count(_ctx: &mut Ctx) -> u8 {
    SLOT_COUNT
}

/// Guest `0x46b308`: the pointer to the file name of save slot `slot`, from the table at
/// [`SLOT_FILE_PTRS`] (not range-checked).
#[port(0x46b308, abi = "eax=slot:u8 -> eax", check = 0xd7e0_b727, clobbers = "eflags")]
pub fn slot_file(ctx: &mut Ctx, slot: u8) -> u32 {
    ctx.rd32(SLOT_FILE_PTRS + slot as u32 * 4)
}

/// Appends the string at `src` to the string at `dst` (from its first NUL on).
fn append(ctx: &mut Ctx, dst: u32, src: u32) {
    let mut end = dst;
    while ctx.rd8(end) != 0 {
        end += 1;
    }
    copy(ctx, end, src);
}

/// Copies the string at `src`, with its NUL, to `dst`.
fn copy(ctx: &mut Ctx, dst: u32, src: u32) {
    let mut i = 0;
    loop {
        let b = ctx.rd8(src + i);
        ctx.wr8(dst + i, b);
        if b == 0 {
            break;
        }
        i += 1;
    }
}

/// Guest `0x46c1b8`: builds the map name of `mission` at `dest`: the prefix at [`MAP_NAME_PREFIX`]
/// with the mission number as two digits at offset 0xc, then for missions 9 (the rival name for
/// [`RIVALS_IN_ZONE`] rivals) and 10, 12 and 17 (the name of the clan 1-3 that likes clan 0 least,
/// the first on a tie) the rival's name from [`RIVAL_NAME_PTRS`], then the suffix.
#[port(0x46c1b8, abi = "eax=mission:u8, edx=dest:u32", check = 0xb7cb_cbfe, clobbers = "eax, edx, eflags")]
pub fn map_name(ctx: &mut Ctx, mission: u8, dest: u32) {
    copy(ctx, dest, MAP_NAME_PREFIX);
    ctx.wr8(dest + 0xc, (mission / 10).wrapping_add(b'0'));
    ctx.wr8(dest + 0xd, (mission % 10).wrapping_add(b'0'));
    let rival = match mission {
        9 => Some(RIVALS_IN_ZONE.get(ctx) as u32),
        10 | 12 | 17 => {
            let (mut lowest, mut clan) = (0x5a_i8, 1u32);
            for c in 1..4u32 {
                let a = crate::diplomacy::attitude(ctx, c as u8, 0) as i8;
                if lowest > a {
                    (lowest, clan) = (a, c);
                }
            }
            Some(clan - 1)
        }
        _ => None,
    };
    if let Some(i) = rival {
        let name = ctx.rd32(RIVAL_NAME_PTRS + i * 4);
        append(ctx, dest, name);
    }
    append(ctx, dest, MAP_NAME_SUFFIX);
}

/// Guest `0x45a5f8`: frees the objective graphics block ([`OBJECTIVE_GFX`]) if it is loaded.
#[port(0x45a5f8, abi = "", check = 0x6ec1_16b3, clobbers = "eax, edx, eflags")]
pub fn free_objective_gfx(ctx: &mut Ctx) {
    let p = OBJECTIVE_GFX.get(ctx);
    if p != 0 {
        crate::memory::free_locked(ctx, p);
    }
}

/// Guest `0x46bc36`: writes the name of a new save into `dest`. The base name is the text of
/// guest string table entry 0x73 with the mission number ([`CAMPAIGN_MISSION`]), formatted with
/// the pattern at `0x494b17`. Each of the ten slot names ([`SLOT_NAMES`]) that starts with it
/// and holds a `(` has the number after the `(` read; the highest of them plus one is formatted
/// with the pattern at `0x494b1e` and appended, and the result is cut to 31 characters and
/// copied to `dest`.
#[port(0x46bc36, abi = "eax=dest:u32", check = 0x46ac_1f3c, clobbers = "eax, eflags")]
pub fn new_save_name(ctx: &mut Ctx, dest: u32) {
    use crate::crt::string::{atoi, strncmp};
    // The frame: 0x13c bytes; the table lookup runs with the mission already pushed.
    ctx.with_stack(0x13c, |ctx, name| {
        let suffix = name + 0x100;
        let table = ctx.with_stack(4, |ctx, _| crate::misc::util::dword_table_get(ctx, 0x73));
        let mission = CAMPAIGN_MISSION.get(ctx) as u32;
        ctx.call(0x48cfbb, crate::port::Regs::default(), &[name, 0x494b17, table, mission]);
        let mut len = 0;
        while ctx.rd8(name + len) != 0 {
            len += 1;
        }
        let mut highest: i32 = 0;
        for slot in 0..SLOT_COUNT as u32 {
            let slot_name = SLOT_NAMES + slot * SLOT_NAME_STRIDE;
            if strncmp(ctx, slot_name, name, len) != 0 {
                continue;
            }
            let mut p = slot_name;
            loop {
                match ctx.rd8(p) {
                    b'(' => break,
                    0 => {
                        p = 0;
                        break;
                    }
                    _ => p = p.wrapping_add(1),
                }
            }
            if p == 0 {
                continue;
            }
            let number = atoi(ctx, p.wrapping_add(1)) as i32;
            if number > highest {
                highest = number;
            }
        }
        let next = highest.wrapping_add(1) as u32;
        ctx.call(0x48cfbb, crate::port::Regs::default(), &[suffix, 0x494b1e, next]);
        let mut at = name + len;
        let mut from = suffix;
        loop {
            let c = ctx.rd8(from);
            ctx.wr8(at, c);
            if c == 0 {
                break;
            }
            from += 1;
            at += 1;
        }
        ctx.wr8(name + 0x1f, 0);
        let mut at = dest;
        let mut from = name;
        loop {
            let c = ctx.rd8(from);
            ctx.wr8(at, c);
            if c == 0 {
                break;
            }
            from += 1;
            at = at.wrapping_add(1);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::port::testing::FlatBackend;

    #[test]
    fn mission_is_zero_extended_with_zero_result_flags() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        CAMPAIGN_MISSION.set(&mut ctx, 0xc3);
        let (ax, fl) = mission(&mut ctx);
        assert_eq!(ax, 0x00c3);
        assert_eq!(fl & 0x8d5, 0x44, "ZF and PF set, SF/CF/AF/OF clear");
    }

    fn put_str(ctx: &mut Ctx, at: u32, s: &str) {
        for (i, b) in s.bytes().chain([0]).enumerate() {
            ctx.wr8(at + i as u32, b);
        }
    }

    #[test]
    fn slots_and_the_campaign_start() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        assert_eq!(slot_name(&mut ctx, 3), 0x496fe8 + 0x60);
        assert_eq!(slot_count(&mut ctx), 10);
        ctx.wr32(SLOT_FILE_PTRS + 8, 0x1234);
        assert_eq!(slot_file(&mut ctx, 2), 0x1234);
        start_campaign(&mut ctx);
        assert_eq!(CAMPAIGN_MISSION.get(&ctx), 1);
    }

    #[test]
    fn map_names_carry_the_mission_number_and_a_rival_name() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        put_str(&mut ctx, MAP_NAME_PREFIX, "\\World\\Monde00");
        put_str(&mut ctx, MAP_NAME_SUFFIX, ".dat");
        for (i, n) in ["A", "B", "C", "D"].iter().enumerate() {
            put_str(&mut ctx, 0x40_9000 + i as u32 * 8, n);
            ctx.wr32(RIVAL_NAME_PTRS + i as u32 * 4, 0x40_9000 + i as u32 * 8);
        }
        let dest = 0x40_a000;
        map_name(&mut ctx, 5, dest);
        assert_eq!(ctx.host_cstr(dest), "\\World\\Monde05.dat");
        RIVALS_IN_ZONE.set(&mut ctx, 2);
        map_name(&mut ctx, 9, dest);
        assert_eq!(ctx.host_cstr(dest), "\\World\\Monde09C.dat");
        // Mission 12: the clan that likes clan 0 least (clan 2 here) names the map.
        crate::layout::players::PLAYERS_PTR.set(&mut ctx, 0x40_6000);
        for (clan, at) in [(1, 10), (2, -20), (3, -5)] {
            crate::layout::players::player(&ctx, clan).set_attitude(&mut ctx, 0, at);
        }
        map_name(&mut ctx, 12, dest);
        assert_eq!(ctx.host_cstr(dest), "\\World\\Monde12B.dat");
    }

    #[test]
    fn objective_graphics_are_freed_when_present() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        OBJECTIVE_GFX.set(&mut ctx, 0);
        free_objective_gfx(&mut ctx);
        let p = crate::memory::alloc_locked(&mut ctx, 16);
        OBJECTIVE_GFX.set(&mut ctx, p);
        free_objective_gfx(&mut ctx);
    }

    #[test]
    fn a_new_save_name_appends_the_next_number() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        CAMPAIGN_MISSION.set(&mut ctx, 3);
        crate::layout::misc::DWORD_TABLE_PTR.set(&mut ctx, 0x40_8000);
        put_str(&mut ctx, 0x40_8100, "Mission ");
        ctx.wr32(0x40_8000 + 0x73 * 4, 0x40_8100);
        ctx.wr_bytes(0x0048_c31c, b"0123456789abcdefghijklmnopqrstuvwxyz");
        for d in b'0'..=b'9' {
            ctx.wr8(crate::crt::string::CTYPE + d as u32 + 1, 0x20);
        }
        ctx.wr_bytes(0x0049_12f5, b"0123456789abcdefghijklmnopqrstuvwxyz");
        put_str(&mut ctx, 0x494b17, "%s%02d");
        put_str(&mut ctx, 0x494b1e, "(%d)");
        put_str(&mut ctx, SLOT_NAMES, "Mission 03(7)");
        put_str(&mut ctx, SLOT_NAMES + SLOT_NAME_STRIDE, "Mission 03(none");
        put_str(&mut ctx, SLOT_NAMES + SLOT_NAME_STRIDE * 2, "Other");
        let dest = 0x40_a000;
        new_save_name(&mut ctx, dest);
        assert_eq!(ctx.host_cstr(dest), "Mission 03(8)");
    }
}
