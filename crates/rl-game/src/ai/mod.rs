//! The computer players: task pool ([`tasks`], [`lists`]), squads ([`squads`]), monster waves
//! ([`waves`]) and per-clan settings (here). `docs/re/AI.md`.

use crate::economy::stock;
use crate::layout::ai::*;
use crate::layout::players::ClanState;
use crate::objectives::{CLAN_COUNT_A, CLAN_COUNT_B};
use crate::port::{Ctx, Mem, port};
use crate::savefile;

pub mod attack;
pub mod building_steps;
pub mod control;
pub mod economy;
pub mod ghosts;
pub mod lists;
pub mod planner;
pub mod profile;
pub mod resource_steps;
pub mod saveload;
pub mod scans;
pub mod squad_moves;
pub mod squad_steps;
pub mod squads;
pub mod steps;
pub mod tasks;
pub mod town;
pub mod unit_events;
pub mod war;
pub mod war_steps;
pub mod waves;
pub mod zones;

#[cfg(test)]
mod attack_tests;
#[cfg(test)]
mod building_step_tests;
#[cfg(test)]
mod control_tests;
#[cfg(test)]
mod economy_tests;
#[cfg(test)]
mod ghost_tests;
#[cfg(test)]
mod planner_tests;
#[cfg(test)]
mod profile_tests;
#[cfg(test)]
mod resource_step_tests;
#[cfg(test)]
mod resource_tests;
#[cfg(test)]
pub(crate) mod saveload_tests;
#[cfg(test)]
mod site_tests;
#[cfg(test)]
mod squad_step_tests;
#[cfg(test)]
mod squad_tests;
#[cfg(test)]
mod step_tests;
#[cfg(test)]
mod task_tests;
#[cfg(test)]
pub(crate) mod test_world;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod unit_event_tests;
#[cfg(test)]
mod war_tests;
#[cfg(test)]
mod war_world_tests;
#[cfg(test)]
mod wave_tests;

/// Guest `0x4846a7`: sets `clan`'s phase ([`AiClan::phase`]) and the value [`AI_PHASE_A`] holds
/// for it.
#[port(0x4846a7, abi = "eax=clan:u32, edx=phase:i8", check = 0x1c8e_e3be, clobbers = "eax, edx, eflags")]
pub fn set_phase_a(ctx: &mut Ctx, clan: u32, phase: i8) {
    let p = phase as i32;
    let r = AiClan::at(clan);
    let v = ctx.rd32(AI_PHASE_A.wrapping_add((p as u32).wrapping_mul(4)));
    r.set_phase_value(ctx, v);
    r.set_phase(ctx, p);
}

/// Guest `0x484b76`: counter `i` of `clan` ([`AiClan::words`]).
#[port(0x484b76, abi = "eax=clan:u32, edx=i:u32 -> eax", check = 0xfbdb_7e6b, clobbers = "edx, eflags")]
pub fn counter(ctx: &mut Ctx, clan: u32, i: u32) -> u16 {
    AiClan::at(clan).words(ctx, i)
}

/// Guest `0x484b96`: [`AiClan::d6c`] of `clan`.
#[port(0x484b96, abi = "eax=clan:u32 -> eax", check = 0x8ae3_b67b, clobbers = "eflags")]
pub fn d6c(ctx: &mut Ctx, clan: u32) -> u32 {
    AiClan::at(clan).d6c(ctx)
}

/// Guest `0x48569a`: loads `clan`'s [`AiClanB`] values for `phase` from the phase tables.
#[port(0x48569a, abi = "eax=clan:u32, edx=phase:i8", check = 0x343e_09f6, clobbers = "eax, edx, eflags")]
pub fn set_phase_b(ctx: &mut Ctx, clan: u32, phase: i8) {
    let p = phase as i32 as u32;
    let r = AiClanB::at(clan);
    let v = ctx.rd32(AI_PHASE_B.wrapping_add(p.wrapping_mul(4)));
    r.set_d10(ctx, v);
    let src = AI_PHASE_QUADS.wrapping_add(p << 4);
    for k in 0..4 {
        let v = ctx.rd32(src.wrapping_add(k * 4));
        r.set_quad(ctx, k, v);
    }
    let v = ctx.rd32(AI_PHASE_C.wrapping_add(p.wrapping_mul(4)));
    r.set_d18(ctx, v);
}

/// Guest `0x485fa3`: [`AiClanB::d1c`] of `clan`.
#[port(0x485fa3, abi = "eax=clan:u32 -> eax", check = 0x74c1_2b1a, clobbers = "eflags")]
pub fn d1c(ctx: &mut Ctx, clan: u32) -> u32 {
    AiClanB::at(clan).d1c(ctx)
}

/// Guest `0x485ff9`: stores the first three [`AiClanB::quad`] values of `clan` through `a`,
/// `b` and `c`, in that order.
#[port(
    0x485ff9,
    abi = "eax=clan:u32, edx=a:u32, ebx=b:u32, ecx=c:u32",
    check = 0x3d0e_07cf,
    clobbers = "eax, edx, ebx, eflags"
)]
pub fn quad_into(ctx: &mut Ctx, clan: u32, a: u32, b: u32, c: u32) {
    let r = AiClanB::at(clan);
    for (k, p) in [a, b, c].into_iter().enumerate() {
        let v = r.quad(ctx, k as u32);
        ctx.wr32(p, v);
    }
}

/// Guest `0x485fb9`: the food, stone and metal scraps `clan` has above its theft floors, summed
/// ([`stock::available`]).
#[port(0x485fb9, abi = "eax=clan:u8 -> eax", check = 0x9edb_d6cb, clobbers = "eflags")]
pub fn stock_total(ctx: &mut Ctx, clan: u8) -> u32 {
    let [food, stone, metal] = stock::available(ctx, clan);
    food as u32 + metal as u32 + stone as u32
}

/// Guest `0x47f8e7`: the first byte of `clan`'s [`ClanState`] in AL, above it `clan << 4`
/// (no range check).
#[port(0x47f8e7, abi = "eax=clan:u32 -> eax", check = 0x1f79_ccc0, clobbers = "eflags")]
pub fn clan_state_byte_reg(ctx: &mut Ctx, clan: u32) -> u32 {
    let a = clan << 4;
    (a & !0xff) | ctx.rd8(ClanState::BASE.wrapping_add(a)) as u32
}

/// Guest `0x48134c`: clears [`CLAN_STATE_TAIL`].
#[port(0x48134c, abi = "", check = 0x5e3b_dc7a, clobbers = "eax, eflags")]
pub fn clear_clan_state_tail(ctx: &mut Ctx) {
    for i in 0..CLAN_STATE_TAIL.len {
        CLAN_STATE_TAIL.set(ctx, i, 0);
    }
}

/// Guest `0x47f31c`: always 1. No caller is known.
#[port(0x47f31c, abi = "-> eax", check = 0x37fc_3dce, clobbers = "eflags")]
pub fn always_one(_ctx: &mut Ctx) -> u32 {
    1
}

/// Guest `0x4826a4`: always 0 (an empty AI hook).
#[port(0x4826a4, abi = "-> eax", check = 0x057a_d033, clobbers = "eflags")]
pub fn always_zero(_ctx: &mut Ctx) -> u32 {
    0
}

/// Guest `0x482936`: always 0 (another empty AI hook).
#[port(0x482936, abi = "-> eax", check = 0x26c0_a38d, clobbers = "eflags")]
pub fn always_zero_b(_ctx: &mut Ctx) -> u32 {
    0
}

/// Guest `0x47f927`: one AI tick of `clan`. Clan 4 (the monsters) runs the wave timers
/// ([`waves::tick`]) and its task list. An eliminated clan does nothing. A clan with both unit
/// counts at 0 for 10 ticks in a row disbands its squads ([`squads::disband`]) and is marked
/// eliminated; a count above 0 resets that streak. Otherwise the steps run in turn and the first
/// non-zero result is returned: [`always_zero_b`], [`economy::queue_builds`],
/// [`economy::economy_step`], [`planner::plan`], then the clan's task list ([`tasks::run_list`]).
#[port(0x47f927, frame = 0x10, abi = "eax=clan:u32 -> eax", check = 0xa5d8_e8b0, clobbers = "edx, eflags")]
pub fn clan_tick(ctx: &mut Ctx, clan: u32) -> u32 {
    let list = TASK_LISTS.wrapping_add(clan << 4);
    if clan == 4 {
        waves::tick(ctx);
        return tasks::run_list(ctx, list);
    }
    let st = ClanState::at(clan);
    if st.eliminated(ctx) != 0 {
        return 0;
    }
    if CLAN_COUNT_B.get(ctx, clan) == 0 && CLAN_COUNT_A.get(ctx, clan) == 0 {
        let n = st.idle_ticks(ctx).wrapping_add(1);
        st.set_idle_ticks(ctx, n);
        if n == 10 {
            squads::disband(ctx, clan);
            st.set_eliminated(ctx, 1);
            return 0;
        }
    } else {
        st.set_idle_ticks(ctx, 0);
    }
    let r = always_zero_b(ctx);
    if r != 0 {
        return r;
    }
    let r = economy::queue_builds(ctx, clan);
    if r != 0 {
        return r;
    }
    let r = economy::economy_step(ctx, clan);
    if r != 0 {
        return r;
    }
    let r = planner::plan(ctx, clan as i32);
    if r != 0 {
        return r;
    }
    tasks::run_list(ctx, list)
}

/// Guest `0x47fbea`: runs [`clan_tick`] for clan `clan` (the low byte of EAX) and returns its
/// result with the low byte set to 1.
#[port(0x47fbea, abi = "eax=clan:u8 -> eax", check = 0x7945_8eed, clobbers = "edx, eflags")]
pub fn clan_tick_done(ctx: &mut Ctx, clan: u8) -> u32 {
    (clan_tick(ctx, clan as u32) & !0xff) | 1
}

/// Guest `0x47fc54`: returns `default` (what is left of a `GetPrivateProfileInt` call).
#[port(0x47fc54, abi = "ebx=default:u32 -> eax", check = 0x90ca_d833)]
pub fn profile_int_default(_ctx: &mut Ctx, default: u32) -> u32 {
    default
}

/// Guest `0x48427f`: reads the four [`AiClan`] records (0x1f0 bytes) from the open file, then
/// returns 0.
#[port(0x48427f, frame = 0x4, abi = "", check = 0x10a1_7bb6, clobbers = "eax, eflags")]
pub fn load_clans(ctx: &mut Ctx) {
    savefile::read(ctx, AiClan::BASE, 0x1f0);
}

/// Guest `0x484293`: writes the four [`AiClan`] records (0x1f0 bytes) to the open file, then
/// returns 0.
#[port(0x484293, frame = 0x4, abi = "", check = 0x10a1_7bb6, clobbers = "eax, eflags")]
pub fn save_clans(ctx: &mut Ctx) {
    savefile::write(ctx, AiClan::BASE, 0x1f0);
}

/// Guest `0x484dd0`: reads the block at `ai_clan + 0x1f0` (0x2a0 bytes) from the open file, then
/// returns 0.
#[port(0x484dd0, frame = 0x4, abi = "", check = 0xcc56_9c33, clobbers = "eax, eflags")]
pub fn load_clans_tail(ctx: &mut Ctx) {
    savefile::read(ctx, AiClan::BASE.wrapping_add(0x1f0), 0x2a0);
}

/// Guest `0x4862f5`: reads the [`AiClanC`] records (0x5654 bytes) from the open file, then returns 0.
#[port(0x4862f5, frame = 0x4, abi = "", check = 0x7497_829b, clobbers = "eax, eflags")]
pub fn load_clan_c(ctx: &mut Ctx) {
    savefile::read(ctx, AiClanC::BASE, 0x5654);
}

/// Guest `0x486309`: writes the [`AiClanC`] records (0x5654 bytes) to the open file, then returns 0.
#[port(0x486309, frame = 0x4, abi = "", check = 0x7497_829b, clobbers = "eax, eflags")]
pub fn save_clan_c(ctx: &mut Ctx) {
    savefile::write(ctx, AiClanC::BASE, 0x5654);
}

/// Guest `0x47f8f1`: starts clan `clan`'s AI: its state byte is set to 1 and its phases (A and B)
/// and its zone parameters are set to 1.
#[port(0x47f8f1, frame = 0x8, abi = "eax=clan:u32", check = 0xc386_b5fe, clobbers = "eax, eflags")]
pub fn start_clan(ctx: &mut Ctx, clan: u32) {
    ctx.wr8(0x51a98c_u32.wrapping_add(clan << 4), 1);
    set_phase_a(ctx, clan, 1);
    set_phase_b(ctx, clan, 1);
    zones::set_params(ctx, clan, 1);
}

/// Guest `0x47fa88`: on winning a mission (the mission 3 or later), each computer clan (1 to 3)
/// finishes research items ([`crate::research::finish_item`]) until the count it has in its
/// area ([`crate::research::record_byte`]) reaches the area's item count, at most once per
/// discovery of this mission ([`crate::research::discoveries`] of clan 0).
#[port(0x47fa88, abi = "", check = 0x4ab0_a2b6, clobbers = "eax, eflags")]
pub fn finish_research_for_clans(ctx: &mut Ctx) {
    use crate::research;
    let discoveries = research::discoveries(ctx, 0) as u32;
    for clan in 1..4u8 {
        if crate::players::controller(ctx, clan) != 2 || crate::campaign::mission(ctx).0 < 3 {
            continue;
        }
        let area = research::area(ctx, clan) as u16;
        for _ in 0..discoveries {
            let item_count = ctx.rd8(0x498464 + area as u32) as u32;
            if (research::record_byte(ctx, clan, area) as u32) < item_count {
                research::finish_item(ctx, clan);
            }
        }
    }
}

/// Guest `0x484214`: sets the four AI phase values from the profile ([`profile_int_default`],
/// so their defaults 2000, 2500, 1000 and 1000): the first is [`AI_PHASE_A`], the rest follow it.
/// Returns 0.
#[port(0x484214, frame = 0x8, abi = "-> eax", check = 0x6352_d7b2, clobbers = "eflags")]
pub fn init_phase_values(ctx: &mut Ctx) -> u32 {
    for (k, default) in [0x7d0, 0x9c4, 0x3e8, 0x3e8].into_iter().enumerate() {
        let v = profile_int_default(ctx, default);
        ctx.wr32(AI_PHASE_A + 4 * k as u32, v);
    }
    0
}
