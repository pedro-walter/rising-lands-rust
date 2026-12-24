//! The steps of the AI script (`RISING.RUL`) that decide and calculate: arithmetic, clans and
//! alliances, and the building and resource counters of a town. [`super::tasks::run_list`] calls
//! each with EAX pointing at its argument dwords and the task list's number (the clan) at +0x1c
//! and the task's index at +0x20; the result is EAX, -1 taking the node's other branch. None
//! of them yields. The names are the script's, in English.

use super::town;
use crate::layout::units::LIST_OWNER;
use crate::port::{Ctx, Mem, port};
use crate::{buildings, campaign, diplomacy, economy, messages, units};

pub(super) const NO: u32 = u32::MAX;
/// What a step that checks a condition returns when it holds.
pub(super) const YES: u32 = 1;
/// A table of bytes by pair of clans (`a + 4 * b`), read both ways: the script's market state
/// of the pair; its other uses are *unverified*.
const PAIR_STATE: u32 = 0x4e2918;
/// The AI's squad records ([`crate::layout::ai::Squad`]), 0x20 bytes each.
const SQUADS: u32 = 0x51a9e0;
/// The clan whose script runs: the number of the task list, at +0x1c of the arguments.
pub(super) const CLAN: u32 = 0x1c;
/// The task's own index, at +0x20 of the arguments.
pub(super) const TASK: u32 = 0x20;

/// The dword `off` bytes into the arguments at `a`.
pub(super) fn arg(ctx: &Ctx, a: u32, off: u32) -> u32 {
    ctx.rd32(a.wrapping_add(off))
}

pub(super) fn bool_step(yes: bool) -> u32 {
    if yes { YES } else { NO }
}

/// Guest `0x46030a` (the pair's market state): 1 when [`PAIR_STATE`] has a nonzero byte for the
/// pair of the first argument and the running clan, in either order, else -1.
#[port(0x46030a, abi = "eax=args:u32 -> eax", check = 0x00e1_49da, clobbers = "eflags")]
pub fn market_state(ctx: &mut Ctx, args: u32) -> u32 {
    let (a, b) = (arg(ctx, args, 0), arg(ctx, args, CLAN));
    let x = ctx.rd8(PAIR_STATE.wrapping_add(a).wrapping_add(b.wrapping_mul(4))) as u32;
    let y = ctx.rd8(PAIR_STATE.wrapping_add(b).wrapping_add(a.wrapping_mul(4))) as u32;
    bool_step(x | y != 0)
}

/// Guest `0x47da7a` (wait): the task (the index at +0x20) waits for the first argument's number
/// of runs, as [`super::tasks::sleep`] sets it, but reading the count from the arguments. Returns 1.
#[port(0x47da7a, abi = "eax=args:u32 -> eax", check = 0x5b44_6c53, clobbers = "eflags")]
pub fn wait(ctx: &mut Ctx, args: u32) -> u32 {
    let task = super::tasks::task_at(arg(ctx, args, TASK));
    ctx.wr8(task + 0x5e, 1);
    let n = arg(ctx, args, 0);
    ctx.wr32(task + 0x14, n);
    YES
}

/// Guest `0x47f322` (evict friendly units from a zone): does nothing and returns -1.
#[port(0x47f322, abi = "-> eax", check = 0x49c1_fba9)]
pub fn evict_friends(_ctx: &mut Ctx) -> u32 {
    NO
}

/// Guest `0x480d56`: the owner of the building whose id is the first argument.
#[port(0x480d56, abi = "eax=args:u32 -> eax", check = 0xf37b_4cdb, clobbers = "eflags")]
pub fn building_owner(ctx: &mut Ctx, args: u32) -> u32 {
    let id = ctx.rd16(args);
    buildings::owner(ctx, id).0 & 0xff
}

/// Guest `0x480d68` (determine the enemy): the owner of the building at the tile of the first
/// argument, or -1 when there is none.
#[port(0x480d68, abi = "eax=args:u32 -> eax", check = 0xf37b_4cdb, clobbers = "eflags")]
pub fn pick_enemy(ctx: &mut Ctx, args: u32) -> u32 {
    let tile = ctx.rd16(args);
    let id = buildings::find_at_tile(ctx, tile) & 0xffff;
    if id == 0xffff {
        return NO;
    }
    buildings::owner(ctx, id as u16).0 & 0xff
}

/// Guest `0x480d97` (set alliance): with a nonzero second argument the running clan and the
/// first argument's clan become allies both ways and each holds the alliance grudge event
/// (0x10) against the other; with 0 an existing alliance of the running clan with it is dissolved on
/// both sides. Returns 1.
#[port(0x480d97, frame = 0xc, abi = "eax=args:u32 -> eax", check = 0x2d6a_546c, clobbers = "eflags")]
pub fn set_alliance(ctx: &mut Ctx, args: u32) -> u32 {
    let a = ctx.rd8(args);
    let me = ctx.rd8(args.wrapping_add(CLAN));
    if arg(ctx, args, 4) != 0 {
        diplomacy::add_ally(ctx, me, a);
        diplomacy::add_ally(ctx, a, me);
        diplomacy::grudge(ctx, me as u32, a as u32, 0x10);
        diplomacy::grudge(ctx, a as u32, me as u32, 0x10);
    } else if diplomacy::allied(ctx, me, a) {
        diplomacy::remove_ally(ctx, me, a);
        diplomacy::remove_ally(ctx, a, me);
    }
    YES
}

/// Guest `0x480e1f` (refuse alliance): when the first argument is the player's own clan
/// ([`LIST_OWNER`]), a message of kind 0xa with the word at +0x1c plus 0x195 is pushed. Returns 1.
#[port(0x480e1f, frame = 8, abi = "eax=args:u32 -> eax", check = 0x82f2_bf21, clobbers = "eflags")]
pub fn refuse_alliance(ctx: &mut Ctx, args: u32) -> u32 {
    let a = arg(ctx, args, 0);
    if LIST_OWNER.get(ctx) as u32 == a {
        let v = ctx.rd16(args.wrapping_add(CLAN)).wrapping_add(0x195);
        messages::push(ctx, 0xa, v);
    } else if a < 4 && ctx.ai_notice_for(a as u8) {
        // Fix C20: the human refused is played on another peer.
        let value = ctx.rd16(args.wrapping_add(CLAN)).wrapping_add(0x195);
        ctx.ai_notice(crate::port::AiNotice { clan: a as u8, kind: 0xa, value, slots: false });
    }
    YES
}

/// Guest `0x480e4f`: 1 when the running clan counts the first argument's clan as an ally, else -1.
#[port(0x480e4f, frame = 4, abi = "eax=args:u32 -> eax", check = 0x30ef_4632, clobbers = "eflags")]
pub fn is_allied(ctx: &mut Ctx, args: u32) -> u32 {
    let b = ctx.rd8(args);
    let a = ctx.rd8(args.wrapping_add(CLAN));
    bool_step(diplomacy::allied(ctx, a, b))
}

/// Guest `0x480e72` (declare war): sets the attitude of both clans (the first argument's and the
/// running clan's) to -50 towards each other. Returns 1.
#[port(0x480e72, frame = 0xc, abi = "eax=args:u32 -> eax", check = 0x563b_fb2a, clobbers = "eflags")]
pub fn declare_war(ctx: &mut Ctx, args: u32) -> u32 {
    let a = ctx.rd8(args);
    let me = ctx.rd8(args.wrapping_add(CLAN));
    diplomacy::set_attitude(ctx, me, a, -50);
    diplomacy::set_attitude(ctx, a, me, -50);
    YES
}

/// The clan (0-3, not the running one) the running clan likes most (`best`) or least. The last
/// of equal attitudes wins for the most liked, the first for the least liked. In a skirmish, whoever is out
/// is passed over, here and in [`find_unallied_clan`].
fn pick_liked(ctx: &mut Ctx, args: u32, edi: u32, best: bool) -> u32 {
    let me = ctx.rd8(args.wrapping_add(CLAN));
    let mut edi = edi;
    let mut cur: i32 = if best { -0x8000 } else { 0x8000 };
    for b in 0..4u32 {
        if b == arg(ctx, args, CLAN) || crate::skirmish::is_out(ctx, b as u8) {
            continue;
        }
        let att = diplomacy::attitude(ctx, me, b as u8) as i32;
        if best && att < cur || !best && att >= cur {
            continue;
        }
        edi = b;
        cur = att;
    }
    edi
}

/// Guest `0x480ea6` (the highest-rated nation): the clan the running clan likes most.
/// EDI is the result when no clan qualifies (never).
#[port(0x480ea6, frame = 0x14, abi = "eax=args:u32, edi=edi:u32 -> eax", check = 0xf17a_b99e, clobbers = "eflags")]
pub fn best_liked_clan(ctx: &mut Ctx, args: u32, edi: u32) -> u32 {
    pick_liked(ctx, args, edi, true)
}

/// Guest `0x480ee2` (the lowest-rated nation): the clan the running clan likes least.
#[port(0x480ee2, frame = 0x14, abi = "eax=args:u32, edi=edi:u32 -> eax", check = 0xf17a_b99e, clobbers = "eflags")]
pub fn least_liked_clan(ctx: &mut Ctx, args: u32, edi: u32) -> u32 {
    pick_liked(ctx, args, edi, false)
}

/// How many of the clans 0-3 other than `skip` (compared as a dword) `who` counts as allies.
fn count_allies(ctx: &mut Ctx, who: u8, skip: u32) -> u32 {
    let mut n = 0;
    for b in 0..4u32 {
        if b != skip && diplomacy::allied(ctx, who, b as u8) {
            n += 1;
        }
    }
    n
}

/// Guest `0x480f16`: how many other clans the running clan counts as allies.
#[port(0x480f16, frame = 0x10, abi = "eax=args:u32 -> eax", check = 0x2724_f2e4, clobbers = "eflags")]
pub fn ally_count(ctx: &mut Ctx, args: u32) -> u32 {
    let me = ctx.rd8(args.wrapping_add(CLAN));
    let skip = arg(ctx, args, CLAN);
    count_allies(ctx, me, skip)
}

/// Guest `0x481034` (sympathy): the running clan's attitude towards the first argument's clan,
/// sign-extended.
#[port(0x481034, frame = 4, abi = "eax=args:u32 -> eax", check = 0x30ef_4632, clobbers = "eflags")]
pub fn attitude(ctx: &mut Ctx, args: u32) -> u32 {
    let b = ctx.rd8(args);
    let a = ctx.rd8(args.wrapping_add(CLAN));
    diplomacy::attitude(ctx, a, b) as i32 as u32
}

/// Guest `0x481075`: how many other clans the first argument's clan counts as allies.
#[port(0x481075, frame = 0x10, abi = "eax=args:u32 -> eax", check = 0x2724_f2e4, clobbers = "eflags")]
pub fn alliance_count(ctx: &mut Ctx, args: u32) -> u32 {
    let who = ctx.rd8(args);
    let skip = arg(ctx, args, 0);
    count_allies(ctx, who, skip)
}

/// Guest `0x4810aa`: the clan (0-3, not the running one) that the running clan has not allied
/// with and likes most (above -50; the first of equals), else -1.
#[port(0x4810aa, frame = 0x18, abi = "eax=args:u32 -> eax", check = 0x3d9a_1c59, clobbers = "eflags")]
pub fn find_unallied_clan(ctx: &mut Ctx, args: u32) -> u32 {
    let me = ctx.rd8(args.wrapping_add(CLAN));
    let skip = arg(ctx, args, CLAN);
    let (mut best, mut found) = (-50i32, 0xffffu32);
    for c in 0..4u32 {
        if c == skip || diplomacy::allied(ctx, me, c as u8) || crate::skirmish::is_out(ctx, c as u8) {
            continue;
        }
        let att = diplomacy::attitude(ctx, me, c as u8) as i32;
        if att > best {
            best = att;
            found = c;
        }
    }
    if found == 0xffff { NO } else { found }
}

/// Guest `0x481133`: the type of the unit whose slot is the first argument.
#[port(0x481133, abi = "eax=args:u32 -> eax", check = 0xf37b_4cdb, clobbers = "eflags")]
pub fn unit_type(ctx: &mut Ctx, args: u32) -> u32 {
    let slot = ctx.rd16(args);
    units::kind(ctx, slot).0 & 0xff
}

/// Guest `0x481146`: sends the unit of the second argument's slot to the first argument's tile
/// when it is active (a state other than 0 and 4). Returns 1.
#[port(0x481146, frame = 8, abi = "eax=args:u32 -> eax", check = 0xb19a_954d, clobbers = "eflags")]
pub fn move_unit(ctx: &mut Ctx, args: u32) -> u32 {
    let slot = ctx.rd16(args.wrapping_add(4));
    if units::ops::is_active(ctx, slot) {
        let tile = ctx.rd16(args);
        units::orders::send_to(ctx, slot, tile);
    }
    YES
}

/// Guest `0x481280`: 1 when the two arguments are equal, else -1.
#[port(0x481280, abi = "eax=args:u32 -> eax", check = 0x4b37_a497, clobbers = "eflags")]
pub fn equal(ctx: &mut Ctx, args: u32) -> u32 {
    bool_step(arg(ctx, args, 0) == arg(ctx, args, 4))
}

/// Guest `0x481296`: 1 when the first argument is greater than the second (signed), else -1.
#[port(0x481296, abi = "eax=args:u32 -> eax", check = 0xeb21_4728, clobbers = "eflags")]
pub fn greater(ctx: &mut Ctx, args: u32) -> u32 {
    bool_step(arg(ctx, args, 0) as i32 > arg(ctx, args, 4) as i32)
}

/// Guest `0x4812ac`: the sum of the two arguments.
#[port(0x4812ac, abi = "eax=args:u32 -> eax", check = 0x5e37_4593, clobbers = "eflags")]
pub fn add(ctx: &mut Ctx, args: u32) -> u32 {
    arg(ctx, args, 0).wrapping_add(arg(ctx, args, 4))
}

/// Guest `0x4812b9`: the first argument less the second, 0 when it is smaller (signed).
#[port(0x4812b9, abi = "eax=args:u32 -> eax", check = 0x1238_60ef, clobbers = "eflags")]
pub fn subtract(ctx: &mut Ctx, args: u32) -> u32 {
    let (a, b) = (arg(ctx, args, 0) as i32, arg(ctx, args, 4) as i32);
    if a < b { 0 } else { a.wrapping_sub(b) as u32 }
}

/// Guest `0x4812d0`: the first argument divided by the second (signed, truncated) times 100,
/// so the quotient is rounded before it is scaled. A zero divisor faults.
#[port(0x4812d0, abi = "eax=args:u32 -> eax", check = 0xc4b3_45b3, clobbers = "eflags")]
pub fn percent(ctx: &mut Ctx, args: u32) -> u32 {
    let (a, b) = (arg(ctx, args, 0) as i32, arg(ctx, args, 4) as i32);
    (a / b).wrapping_mul(100) as u32
}

/// Guest `0x4812f4`: the first argument.
#[port(0x4812f4, abi = "eax=args:u32 -> eax", check = 0x8f5c_7e0a)]
pub fn assign(ctx: &mut Ctx, args: u32) -> u32 {
    arg(ctx, args, 0)
}

/// Guest `0x4812f7`: the campaign mission number.
#[port(0x4812f7, abi = "-> eax", check = 0x0beb_7c21, clobbers = "eflags")]
pub fn mission_number(ctx: &mut Ctx) -> u32 {
    campaign::mission(ctx).0 as u32
}

/// Guest `0x481302`: the first argument divided by the second (signed, truncated), -1 when the
/// second is 0.
#[port(0x481302, abi = "eax=args:u32 -> eax", check = 0x0b30_f6da, clobbers = "eflags")]
pub fn divide(ctx: &mut Ctx, args: u32) -> u32 {
    let b = arg(ctx, args, 4) as i32;
    if b == 0 {
        return NO;
    }
    (arg(ctx, args, 0) as i32 / b) as u32
}

/// Guest `0x481372`: word number `first argument` of a buffer of the unit stats words 1, 3 and 2
/// of the type in the second argument (an index past the three reads what the stack holds).
#[port(0x481372, frame = 0x18, abi = "eax=args:u32 -> eax", check = 0x174c_449d, clobbers = "eflags")]
pub fn unit_cost(ctx: &mut Ctx, args: u32) -> u32 {
    ctx.with_stack(0x18, |ctx, buf| {
        let kind = ctx.rd8(args.wrapping_add(4));
        units::records::stat_words_out(ctx, kind, buf, buf + 2, buf + 4);
        let i = arg(ctx, args, 0);
        ctx.rd16(buf.wrapping_add(i.wrapping_mul(2))) as u32
    })
}

/// Guest `0x481399`: as [`unit_cost`] for the three building-type words of the type in the
/// second argument ([`buildings::type_fields`]).
#[port(0x481399, frame = 0x18, abi = "eax=args:u32 -> eax", check = 0x174c_449d, clobbers = "eflags")]
pub fn building_cost(ctx: &mut Ctx, args: u32) -> u32 {
    ctx.with_stack(0x18, |ctx, buf| {
        let kind = ctx.rd8(args.wrapping_add(4));
        buildings::type_fields(ctx, kind, buf, buf + 2, buf + 4);
        let i = arg(ctx, args, 0);
        ctx.rd16(buf.wrapping_add(i.wrapping_mul(2))) as u32
    })
}

/// Guest `0x481400`: 1 when the running clan's stock of the resource in the first argument (0
/// food, 1 stone, 2 metal scraps, 3 a zero) is at least the second argument (signed), else -1.
#[port(0x481400, frame = 0x18, abi = "eax=args:u32 -> eax", check = 0x174c_449d, clobbers = "eflags")]
pub fn has_resource(ctx: &mut Ctx, args: u32) -> u32 {
    ctx.with_stack(0x18, |ctx, buf| {
        let clan = ctx.rd8(args.wrapping_add(CLAN));
        economy::stock::amounts_into(ctx, buf, buf + 2, buf + 4, buf + 6, clan);
        let i = arg(ctx, args, 0);
        let have = ctx.rd16(buf.wrapping_add(i.wrapping_mul(2))) as i32;
        bool_step(have >= arg(ctx, args, 4) as i32)
    })
}

/// Guest `0x482610`: a building of the first argument's type is no longer under way, and the
/// waits for it are abandoned ([`town::drop_under_way`], [`town::abort_waits`]). Returns 1.
#[port(0x482610, frame = 8, abi = "eax=args:u32 -> eax", check = 0xfef7_9940, clobbers = "eflags")]
pub fn building_aborted(ctx: &mut Ctx, args: u32) -> u32 {
    let (clan, kind) = (arg(ctx, args, CLAN), arg(ctx, args, 0));
    town::drop_under_way(ctx, clan, kind);
    let (clan, kind) = (arg(ctx, args, CLAN), arg(ctx, args, 0));
    town::abort_waits(ctx, clan, kind);
    YES
}

/// Guest `0x482630`: a building of the first argument's type is finished: it is no longer under
/// way and counts as built ([`town::drop_under_way`], [`town::add_built`]). Returns 1.
#[port(0x482630, frame = 8, abi = "eax=args:u32 -> eax", check = 0xfef7_9940, clobbers = "eflags")]
pub fn building_finished(ctx: &mut Ctx, args: u32) -> u32 {
    let (clan, kind) = (arg(ctx, args, CLAN), arg(ctx, args, 0));
    town::drop_under_way(ctx, clan, kind);
    let (clan, kind) = (arg(ctx, args, CLAN), arg(ctx, args, 0));
    town::add_built(ctx, clan, kind);
    YES
}

/// Guest `0x48264a`: 1 when the running clan has a building of the first argument's type under
/// way, else -1.
#[port(0x48264a, frame = 4, abi = "eax=args:u32 -> eax", check = 0x67f1_3fe9, clobbers = "eflags")]
pub fn building_under_way(ctx: &mut Ctx, args: u32) -> u32 {
    let (clan, kind) = (arg(ctx, args, CLAN), arg(ctx, args, 0));
    bool_step(town::under_way_count(ctx, clan, kind) > 0)
}

/// Guest `0x482667`: a building of the first argument's type has been started
/// ([`town::add_under_way`]). Returns 1.
#[port(0x482667, frame = 4, abi = "eax=args:u32 -> eax", check = 0x42f2_98aa, clobbers = "eflags")]
pub fn building_started(ctx: &mut Ctx, args: u32) -> u32 {
    let (clan, kind) = (arg(ctx, args, CLAN), arg(ctx, args, 0));
    town::add_under_way(ctx, clan, kind);
    YES
}

/// Guest `0x482679`: the task waits (kind 2) with the first argument as the value until a
/// building is finished ([`town::request`]). Returns 1.
#[port(0x482679, frame = 0xc, abi = "eax=args:u32 -> eax", check = 0xcf6f_7553, clobbers = "eflags")]
pub fn wait_building_finished(ctx: &mut Ctx, args: u32) -> u32 {
    let (clan, value, task) = (arg(ctx, args, CLAN), arg(ctx, args, 0), arg(ctx, args, TASK));
    town::request(ctx, clan, 2, value, task);
    YES
}

/// Guest `0x482697`: as [`wait_building_finished`] with the second argument as the wait's kind
/// (a building message). Returns 1.
#[port(0x482697, frame = 0xc, abi = "eax=args:u32 -> eax", check = 0xfcc5_683d, clobbers = "eflags")]
pub fn wait_building_message(ctx: &mut Ctx, args: u32) -> u32 {
    let (task, value, kind) = (arg(ctx, args, TASK), arg(ctx, args, 0), arg(ctx, args, 4));
    let clan = arg(ctx, args, CLAN);
    town::request(ctx, clan, kind, value, task);
    YES
}

/// Guest `0x485d53`: when the second argument is above 0, the task waits for that amount of the
/// resource in the first argument ([`town::resource_request`]). Returns 1.
#[port(0x485d53, frame = 0xc, abi = "eax=args:u32 -> eax", check = 0x85a7_3dfd, clobbers = "eflags")]
pub fn wait_resource(ctx: &mut Ctx, args: u32) -> u32 {
    let amount = arg(ctx, args, 4) as i32;
    if amount > 0 {
        let (clan, kind, task) = (arg(ctx, args, CLAN), arg(ctx, args, 0), arg(ctx, args, TASK));
        town::resource_request(ctx, clan, kind, amount as u32, task);
    }
    YES
}

/// Guest `0x4897a5`: sets the behaviour byte (+0x1b) of the squad in the first argument to the
/// second; -1 when that squad's address wraps to 0.
#[port(0x4897a5, abi = "eax=args:u32 -> eax", check = 0xcd94_af8b, clobbers = "eflags")]
pub fn set_behaviour(ctx: &mut Ctx, args: u32) -> u32 {
    let sq = arg(ctx, args, 0).wrapping_shl(5).wrapping_add(SQUADS);
    if sq == 0 {
        return NO;
    }
    let v = ctx.rd8(args.wrapping_add(4));
    ctx.wr8(sq.wrapping_add(0x1b), v);
    YES
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::port::testing::FlatBackend;

    const ARGS: u32 = 0x60_0000;

    fn args(ctx: &mut Ctx, a0: u32, a1: u32, clan: u32, task: u32) {
        ctx.wr32(ARGS, a0);
        ctx.wr32(ARGS + 4, a1);
        ctx.wr32(ARGS + CLAN, clan);
        ctx.wr32(ARGS + TASK, task);
    }

    #[test]
    fn arithmetic() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        args(&mut ctx, 250, 100, 1, 0);
        assert_eq!((add(&mut ctx, ARGS), subtract(&mut ctx, ARGS), percent(&mut ctx, ARGS)), (350, 150, 200));
        assert_eq!((equal(&mut ctx, ARGS), greater(&mut ctx, ARGS), divide(&mut ctx, ARGS)), (NO, YES, 2));
        args(&mut ctx, 3, 7, 1, 0);
        assert_eq!((subtract(&mut ctx, ARGS), greater(&mut ctx, ARGS), assign(&mut ctx, ARGS)), (0, NO, 3));
        args(&mut ctx, u32::MAX, 0, 1, 0);
        // The dividend is not read when the divisor is 0.
        assert_eq!(divide(&mut ctx, ARGS), NO);
        // Signed: -1 is below 0.
        assert_eq!(greater(&mut ctx, ARGS), NO);
    }

    #[test]
    fn wait_sets_the_task_counter() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        args(&mut ctx, 9, 0, 1, 4);
        assert_eq!(wait(&mut ctx, ARGS), YES);
        let t = super::super::tasks::task_at(4);
        assert_eq!((ctx.rd8(t + 0x5e), ctx.rd32(t + 0x14)), (1, 9));
    }

    #[test]
    fn behaviour_byte_and_the_zero_squad() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        args(&mut ctx, 2, 7, 1, 0);
        assert_eq!(set_behaviour(&mut ctx, ARGS), YES);
        assert_eq!(ctx.rd8(SQUADS + 2 * 0x20 + 0x1b), 7);
        // A squad number that wraps the address to 0 is refused.
        args(&mut ctx, SQUADS.wrapping_neg() >> 5 | 0x8000_0000, 7, 1, 0);
        assert_eq!(set_behaviour(&mut ctx, ARGS), NO);
    }

    #[test]
    fn town_counters() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        args(&mut ctx, 5, 0, 2, 0);
        assert_eq!(building_under_way(&mut ctx, ARGS), NO);
        assert_eq!(building_started(&mut ctx, ARGS), YES);
        assert_eq!(building_started(&mut ctx, ARGS), YES);
        assert_eq!(town::under_way_count(&mut ctx, 2, 5), 2);
        assert_eq!(building_under_way(&mut ctx, ARGS), YES);
        assert_eq!(building_finished(&mut ctx, ARGS), YES);
        assert_eq!(town::under_way_count(&mut ctx, 2, 5), 1);
        let rec = crate::layout::ai::AiClan::at(2).addr;
        assert_eq!((ctx.rd16(rec + 10), ctx.rd32(rec + 0x6c)), (1, 1));
    }

    #[test]
    fn resource_waits_link_up_and_sleep() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        let head = 0x51ba80 + 0xa8;
        ctx.wr32(head, u32::MAX);
        args(&mut ctx, 2, 30, 1, 5);
        assert_eq!(wait_resource(&mut ctx, ARGS), YES);
        args(&mut ctx, 2, 12, 1, 6);
        assert_eq!(wait_resource(&mut ctx, ARGS), YES);
        // Not above 0: nothing is requested.
        args(&mut ctx, 2, 0, 1, 7);
        assert_eq!(wait_resource(&mut ctx, ARGS), YES);
        let (t5, t6) = (super::super::tasks::task_at(5), super::super::tasks::task_at(6));
        assert_eq!(ctx.rd32(head), 5);
        assert_eq!(ctx.rd32(t5 + 8), 6);
        assert_eq!(ctx.rd32(t6 + 8), u32::MAX);
        assert_eq!((ctx.rd32(t6 + 0x10), ctx.rd8(t6 + 0x5d), ctx.rd8(t6 + 0x5e)), (12, 2, 1));
        assert_eq!(ctx.rd32(0x51ba5c + 0xa8 + 8), 42);
    }

    #[test]
    fn abort_waits_unlinks_the_matching_tasks() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        args(&mut ctx, 3, 0, 1, 5);
        let head = crate::layout::ai::AiClan::at(1).addr + 0x68;
        ctx.wr32(head, u32::MAX);
        // Two waits for building type 3 (kind 2) and one for type 4.
        for (task, kind) in [(5, 3), (6, 4), (7, 3)] {
            args(&mut ctx, kind, 0, 1, task);
            wait_building_finished(&mut ctx, ARGS);
        }
        args(&mut ctx, 3, 0, 1, 5);
        building_aborted(&mut ctx, ARGS);
        let [t5, t6, t7] = [5, 6, 7].map(super::super::tasks::task_at);
        assert_eq!(ctx.rd32(head), 6);
        assert_eq!(ctx.rd32(t6 + 8), u32::MAX);
        assert_eq!((ctx.rd8(t5 + 0x5d), ctx.rd8(t7 + 0x5d), ctx.rd8(t6 + 0x5d)), (0xff, 0xff, 2));
    }
    #[test]
    fn c23_neighbours_that_wait_for_the_same_building_all_leave_the_list() {
        use crate::ai::test_world::{ai_world, fixed};
        // Without the fix the second of two in a row stays behind the one that waits on.
        for (is_fixed, left) in [(false, [5, 7].as_slice()), (true, &[5])] {
            let mut b = if is_fixed { fixed(ai_world()) } else { ai_world() };
            let mut ctx = b.ctx();
            let head = crate::layout::ai::AiClan::at(1).addr + 0x68;
            ctx.wr32(head, u32::MAX);
            for (task, kind) in [(5, 4), (6, 3), (7, 3), (8, 3)] {
                args(&mut ctx, kind, 0, 1, task);
                wait_building_finished(&mut ctx, ARGS);
            }
            args(&mut ctx, 3, 0, 1, 5);
            building_aborted(&mut ctx, ARGS);
            let mut found = vec![];
            let mut at = ctx.rd32(head);
            while at != u32::MAX {
                found.push(at);
                at = ctx.rd32(super::super::tasks::task_at(at) + 8);
            }
            assert_eq!(found[..left.len().min(found.len())], *left, "{is_fixed}");
            assert_eq!(found.len() == 1, is_fixed);
        }
    }
}
