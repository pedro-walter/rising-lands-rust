//! Campaign progress.

use crate::layout::CAMPAIGN_MISSION;
use crate::layout::misc::*;
use crate::layout::objectives::{OBJECTIVE_GFX, RIVALS_IN_ZONE};
use crate::port::{Ctx, Mem, port};
use crate::rules::Fix;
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
///
/// The original goes by what the clans think now, so a mission begun again may have another map. With fix C50 it
/// goes by what they thought when the mission before ended ([`crate::players::Players::saved`]), as at its first start.
#[port(0x46c1b8, abi = "eax=mission:u8, edx=dest:u32", check = 0xb7cb_cbfe, clobbers = "eax, edx, eflags")]
pub fn map_name(ctx: &mut Ctx, mission: u8, dest: u32) {
    copy(ctx, dest, MAP_NAME_PREFIX);
    ctx.wr8(dest + 0xc, (mission / 10).wrapping_add(b'0'));
    ctx.wr8(dest + 0xd, (mission % 10).wrapping_add(b'0'));
    let rival = match mission {
        9 => Some(RIVALS_IN_ZONE.get(ctx) as u32),
        10 | 12 | 17 => {
            let (mut lowest, mut clan) = (0x5a_i8, 1u32);
            let at_start = ctx.rules().has(Fix::C50);
            for c in 1..4u32 {
                let a = match ctx.state().players.saved.get(c as usize) {
                    Some(saved) if at_start => saved.attitude[0] as i8,
                    _ => crate::diplomacy::attitude(ctx, c as u8, 0) as i8,
                };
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
/// copied to `dest`. A skirmish has a base name of its own ([`crate::skirmish::texts`]).
#[port(0x46bc36, abi = "eax=dest:u32", check = 0x46ac_1f3c, clobbers = "eax, eflags")]
pub fn new_save_name(ctx: &mut Ctx, dest: u32) {
    use crate::crt::string::{atoi, strncmp};
    // The frame: 0x13c bytes; the table lookup runs with the mission already pushed.
    ctx.with_stack(0x13c, |ctx, name| {
        let suffix = name + 0x100;
        let table = ctx.with_stack(4, |ctx, _| crate::misc::util::dword_table_get(ctx, 0x73));
        let mission = CAMPAIGN_MISSION.get(ctx) as u32;
        match crate::skirmish::texts::save_name(ctx) {
            Some(own) => ctx.wr_bytes(name, &own),
            None => {
                ctx.call(0x48cfbb, crate::port::Regs::default(), &[name, 0x494b17, table, mission]);
            }
        }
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
    use crate::layout::objectives::OBJECTIVE_GFX;
    use crate::port::testing::FlatBackend;
    use crate::rules::{Profile, Rules};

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
        crate::players::alloc_players(&mut ctx);
        for (clan, at) in [(1, 10), (2, -20), (3, -5)] {
            crate::layout::players::player(clan).set_attitude(&mut ctx, 0, at);
        }
        map_name(&mut ctx, 12, dest);
        assert_eq!(ctx.host_cstr(dest), "\\World\\Monde12B.dat");
    }

    /// Clan 2 liked the player least when the mission began, clan 3 does now.
    #[test]
    fn a_mission_begun_again_keeps_its_map_under_fixed() {
        for (profile, want) in [(Profile::Original, ["C", "C", "C"]), (Profile::Fixed, ["B", "B", "B"])] {
            let mut b = FlatBackend::default();
            b.rules = Rules::from(profile);
            let mut ctx = b.ctx();
            put_str(&mut ctx, MAP_NAME_PREFIX, "\\World\\Monde00");
            put_str(&mut ctx, MAP_NAME_SUFFIX, ".dat");
            for (i, n) in ["A", "B", "C", "D"].iter().enumerate() {
                put_str(&mut ctx, 0x40_9000 + i as u32 * 8, n);
                ctx.wr32(RIVAL_NAME_PTRS + i as u32 * 4, 0x40_9000 + i as u32 * 8);
            }
            crate::players::alloc_players(&mut ctx);
            let think = |ctx: &mut Ctx, at: [i16; 3]| {
                for (clan, at) in (1..).zip(at) {
                    crate::layout::players::player(clan).set_attitude(ctx, 0, at);
                }
            };
            think(&mut ctx, [10, -20, -5]);
            crate::players::save_diplomacy(&mut ctx);
            think(&mut ctx, [10, 30, -5]);
            let names = [10, 12, 17].map(|mission| {
                map_name(&mut ctx, mission, 0x40_a000);
                ctx.host_cstr(0x40_a000)
            });
            let want: Vec<_> =
                [10, 12, 17].iter().zip(want).map(|(m, v)| format!("\\World\\Monde{m}{v}.dat")).collect();
            assert_eq!(names.to_vec(), want, "{profile:?}");
        }
    }

    #[test]
    fn a_new_save_name_reads_the_numbered_save_names_of_its_mission() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        // The text table entry 0x73 is the mission's name, and the two patterns (at the game's
        // addresses) are synthetic here: the name is the entry itself, the suffix is empty.
        crate::layout::misc::DWORD_TABLE_PTR.set(&mut ctx, 0x40_7000);
        ctx.wr32(0x40_7000 + 0x73 * 4, 0x40_8000);
        put_str(&mut ctx, 0x40_8000, "Partie");
        put_str(&mut ctx, 0x494b17, "%s");
        put_str(&mut ctx, 0x494b1e, "");
        CAMPAIGN_MISSION.set(&mut ctx, 1);
        put_str(&mut ctx, SLOT_NAMES, "Partie(2)");
        put_str(&mut ctx, SLOT_NAMES + 3 * SLOT_NAME_STRIDE, "Partie(7)");
        put_str(&mut ctx, SLOT_NAMES + 4 * SLOT_NAME_STRIDE, "Autre(9)");
        new_save_name(&mut ctx, 0x40_a000);
        assert_eq!(ctx.host_cstr(0x40_a000), "Partie");
        // With a number pattern: one above the highest number of the mission's names (7), and
        // "Autre(9)" does not count. `%d` takes its digits from a table the game loads from the
        // exe, and reading the numbers needs the digit class of the character table; synthetic
        // memory has neither, so the test writes them.
        use crate::crt::string::{CTYPE, DIGIT, UTOA_DIGITS};
        ctx.wr_bytes(UTOA_DIGITS, b"0123456789abcdefghijklmnopqrstuvwxyz");
        for c in b'0'..=b'9' {
            ctx.wr8(CTYPE + c as u32 + 1, DIGIT);
        }
        put_str(&mut ctx, 0x494b1e, "(%d)");
        new_save_name(&mut ctx, 0x40_a000);
        assert_eq!(ctx.host_cstr(0x40_a000), "Partie(8)");
        // A skirmish is called so where the texts are ours, and numbered by itself.
        crate::skirmish::pretend(&mut ctx, crate::skirmish::MISSION);
        new_save_name(&mut ctx, 0x40_a000);
        assert_eq!(ctx.host_cstr(0x40_a000), "Partie(8)");
        drop(ctx);
        b.own_texts = true;
        let mut ctx = b.ctx();
        put_str(&mut ctx, SLOT_NAMES + 5 * SLOT_NAME_STRIDE, "Jogo personalizado(2)");
        new_save_name(&mut ctx, 0x40_a000);
        assert_eq!(ctx.host_cstr(0x40_a000), "Jogo personalizado(3)");
    }

    #[test]
    fn the_objective_graphics_are_freed_when_loaded() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        // Nothing loaded: the block stays live.
        let p = crate::memory::alloc_locked(&mut ctx, 64);
        free_objective_gfx(&mut ctx);
        assert_eq!(ctx.host().heap.size(p), Some(64));
        // Loaded: its block is freed (the pointer itself is left as it was, as in the original).
        OBJECTIVE_GFX.set(&mut ctx, p);
        free_objective_gfx(&mut ctx);
        assert_eq!(ctx.host().heap.size(p), None);
        assert_eq!(OBJECTIVE_GFX.get(&ctx), p);
    }
}
