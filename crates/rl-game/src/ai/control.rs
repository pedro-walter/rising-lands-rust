//! The AI's zone targets and unit hand-outs (P3-040): the per-zone target lists (8-byte entries
//! from +0x10 of an [`AiZone`], their count at +0xe), picking a unit type to train, and small
//! helpers. Roles of fields are *unverified* unless a port says so.

use super::{counter, d6c, squads, tasks};
use crate::layout::ai::{AI_UNIT_VALUES, AI_ZONES, AiClanC, AiZone, Squad, ai_zone};
use crate::layout::buildings::Building;
use crate::layout::units::{UNITS_PTR, Unit, unit};
use crate::misc::util::dist_sq;
use crate::port::{Ctx, Mem, port};
use crate::rules::Fix;
use crate::units::{orders, records, state};

fn unit_rec(ctx: &Ctx, slot: u32) -> Unit {
    unit(ctx, slot)
}

/// Guest `0x47fc1b`: when `recipient` is an AI clan, starts its task of kind 0x28 with
/// `proposer` as the first key.
#[port(
    0x47fc1b,
    frame = 0xc,
    abi = "eax=proposer:u8, edx=recipient:u8",
    check = 0xbde9_c625,
    clobbers = "eax, edx, eflags"
)]
pub fn start_proposal_task(ctx: &mut Ctx, proposer: u8, recipient: u8) {
    if crate::players::controller(ctx, recipient) == 2 {
        tasks::add(ctx, recipient as u32, 0x28, proposer as u32, 0, 0, 0, 0, 0);
    }
}

/// Guest `0x488cea`: when zone `zone` of `clan` has a task (its dword at +8 is not -1), resets
/// that task ([`tasks::reset`]) with `value`.
#[port(
    0x488cea,
    frame = 0x8,
    abi = "eax=clan:u32, edx=zone:u32, ebx=value:u32",
    check = 0x3d9a_5a16,
    clobbers = "eax, edx, eflags"
)]
pub fn reset_zone_task(ctx: &mut Ctx, clan: u32, zone: u32, value: u32) {
    let task = ai_zone(clan, zone).task(ctx);
    if task != 0xffff_ffff {
        tasks::reset(ctx, task, value);
    }
}

/// Guest `0x488dfc`: the squared distance between two tiles (`y << 8 | x`, y read as a word).
#[port(0x488dfc, frame = 0x8, abi = "eax=a:u32, edx=b:u32 -> eax", check = 0xd7d8_f5c7, clobbers = "edx, eflags")]
pub fn tile_dist_sq(ctx: &mut Ctx, a: u32, b: u32) -> u32 {
    dist_sq(ctx, a as u8 as u16, (a >> 8) as u16, b as u8 as u16, (b >> 8) as u16)
}

/// Guest `0x489300`: a random building of type `kind` and owner `owner` (at most 200 are
/// considered): its tile, or 0xffff when there is none.
#[port(0x489300, abi = "eax=owner:u8, edx=kind:u8 -> eax", check = 0x1cd6_612e, clobbers = "edx, eflags")]
pub fn random_building_tile(ctx: &mut Ctx, owner: u8, kind: u8) -> u32 {
    let mut found = Vec::new();
    let mut start = 0u32;
    loop {
        let id = (crate::buildings::find_next(ctx, start & 0xffff, kind, owner) & 0xffff) as u16;
        if id == 0xffff {
            break;
        }
        found.push(id);
        start = id as u32 + 1;
    }
    if found.is_empty() {
        return 0xffff;
    }
    let pick = crate::rng::rand(ctx) % found.len() as u32;
    crate::buildings::tile(ctx, found[pick as usize]) as u32
}

/// Guest `0x489d6c`: sends unit `slot` to the tile in its word at +0x7c, then clears its word at
/// +0xb8 (-1). Returns the unit table pointer, as the original leaves it in EAX. No known caller.
#[port(0x489d6c, abi = "eax=slot:u32 -> eax", check = 0xcbb1_d145, clobbers = "edx, eflags")]
pub fn send_unit_to_tile(ctx: &mut Ctx, slot: u32) -> u32 {
    let tile = unit(ctx, slot).next_tile(ctx);
    orders::send_to(ctx, slot as u16, tile);
    let table = UNITS_PTR.get(ctx);
    unit(ctx, slot).set_target(ctx, 0xffff);
    table
}

/// Guest `0x4864c1`: sets up the zones of the AI clans. For each AI clan: clears the three
/// dwords at +0xc, +0x10 and +0x14 of its [`AiClanC`] to 0xff, takes a squad of kind 9 (+4) and,
/// while its first squad of kind 0 has a unit of the type mask 9, moves the unit (taking it off the clan head) in
/// until their summed values ([`AI_UNIT_VALUES`]) reach `d6c * (+8)`, then marks its 16 zones free.
/// The 16 zones of the extra record behind the four are marked free too. Returns 0.
#[port(0x4864c1, frame = 0x24, abi = "-> eax", check = 0x4ab0_a2b6, clobbers = "eflags")]
pub fn init_zones(ctx: &mut Ctx) -> u32 {
    for clan in 0..4u32 {
        if crate::players::controller(ctx, clan as u8) == 2 {
            let rec = AiClanC::at(clan);
            for i in [0, 2, 1] {
                rec.set_last_picked(ctx, i, 0xff);
            }
            let squad = squads::alloc(ctx, clan, 9);
            rec.set_squad(ctx, squad);
            if squad != 0 {
                let mut sum = 0u32;
                loop {
                    let u = squads::find_with_mask(ctx, clan, 9) as u16;
                    if u == 0xffff {
                        break;
                    }
                    let limit = d6c(ctx, clan).wrapping_mul(rec.d8(ctx));
                    if sum as i32 >= limit as i32 {
                        break;
                    }
                    squads::remove_from_clan_head(ctx, clan, u);
                    let s = rec.squad(ctx) as u32;
                    squads::add_unit(ctx, s, u);
                    let kind = unit_rec(ctx, u as u32).kind(ctx) as u32;
                    sum = sum.wrapping_add(AI_UNIT_VALUES.get(ctx, kind));
                }
            }
            for z in 0..AI_ZONES {
                let zone = ai_zone(clan, z);
                zone.set_squad(ctx, u32::MAX);
                zone.set_tile(ctx, u32::MAX);
                zone.set_task(ctx, u32::MAX);
                zone.set_radius(ctx, 0);
                zone.set_target_count(ctx, 0);
            }
        }
    }
    for z in 0..AI_ZONES {
        // The record behind the four clans', without the task.
        let zone = ai_zone(4, z);
        zone.set_squad(ctx, u32::MAX);
        zone.set_tile(ctx, u32::MAX);
        zone.set_radius(ctx, 0);
        zone.set_target_count(ctx, 0);
    }
    0
}

/// Guest `0x486e39`: picks a unit type of the (type, level) pairs at `list` (ended by 0xff) for
/// `clan` to train. A type counts when the clan may ([`records::kind_pair_flag`]) and has the
/// level's counter above 0; those are flagged in the clan's [`AiClanC::train`] (their number kept).
/// Unless `flag` is 0xff and no task of kind 3 has `flag` as its first key already, nothing is
/// picked (0xff). Else the flagged types are tried from the list's start (the same entry again
/// each time one does not fit, as many times as there are flagged types) until one whose three
/// stat words fit under the budgets at `a` (first, strictly), `b` and `c`: it is subtracted from
/// them, a task of kind 3 for it is queued and the type is returned. 0xff when none fit. With fix
/// C24 each flagged type of the list is tried once, in order, instead of the first again and again.
#[port(
    0x486e39,
    frame = 0x3c,
    abi = "eax=clan:u32, edx=list:u32, ebx=a:u32, ecx=b:u32 -> eax",
    pop = 8,
    check = 0x784b_6b80,
    clobbers = "edx, ebx, ecx, eflags"
)]
pub fn pick_unit_to_train(ctx: &mut Ctx, clan: u32, list: u32, a: u32, b: u32) -> u32 {
    // The two stack arguments: `c` is read only when the first two budgets fit.
    let sp = ctx.sp();
    let flag = ctx.rd32(sp.wrapping_add(8));
    let squad9 = squads::head(ctx, clan, 9);
    if flag != 0xff && tasks::find_with(ctx, clan, 3, 1, [flag, 0, 0, 0, 0, 0]) != -1 {
        return 0xff;
    }
    let rec = AiClanC::at(clan);
    let mut count = 0i32;
    let mut p = list;
    while ctx.rd8(p) != 0xff {
        let ty = ctx.rd8(p);
        if records::kind_pair_flag(ctx, clan as u8, ty) != 0
            && counter(ctx, clan, ctx.rd8(p.wrapping_add(1)) as u32) > 0
        {
            count += 1;
            rec.set_train(ctx, ty as u32, 1);
        } else {
            rec.set_train(ctx, ty as u32, 0);
        }
        p = p.wrapping_add(2);
    }
    if count <= 0 {
        return 0xff;
    }
    let c24 = ctx.rules().has(Fix::C24);
    let mut p = list;
    let mut i = 0;
    while if c24 { ctx.rd8(p) != 0xff } else { i < count } {
        let ty = ctx.rd8(p) as u32;
        if rec.train(ctx, ty) == 0 {
            p = p.wrapping_add(2);
            continue;
        }
        let (wa, wb, wc) = ctx.with_stack(0x3c, |ctx, esp| {
            records::price_out(ctx, clan as u8, ty as u8, esp, esp + 4, esp + 8);
            (ctx.rd16(esp), ctx.rd16(esp + 4), ctx.rd16(esp + 8))
        });
        if wa >= ctx.rd16(a) || wb > ctx.rd16(b) {
            i += 1;
            if c24 {
                p = p.wrapping_add(2);
            }
            continue;
        }
        let c = ctx.rd32(sp.wrapping_add(4));
        if wc > ctx.rd16(c) {
            i += 1;
            if c24 {
                p = p.wrapping_add(2);
            }
            continue;
        }
        let sq = Squad::at(squad9 as u32);
        if sq.addr != 0 && sq.units(ctx) != 0 {
            let mut u = squads::first_unit(ctx, squad9 as u32) & 0xffff;
            while u != 0xffff {
                u = squads::next_unit(ctx) & 0xffff;
            }
        }
        d6c(ctx, clan);
        tasks::add(ctx, clan, 3, ty, 0, 0, 0, 0, 0);
        ctx.wr16(a, ctx.rd16(a).wrapping_sub(wa));
        ctx.wr16(b, ctx.rd16(b).wrapping_sub(wb));
        ctx.wr16(c, ctx.rd16(c).wrapping_sub(wc));
        return ty;
    }
    0xff
}

/// Guest `0x487e2a`: takes the unit or building `id` (bit 15: a building) out of zone `zone` of
/// the clan `clan`, unless that clan owns it or `id` is 0xffff: the first entry (8 bytes from
/// +0x10 of the zone, a word `id` each) that holds it is removed and the entries behind it move up.
#[port(
    0x487e2a,
    frame = 0x10,
    abi = "eax=clan:u32, edx=zone:u32, ebx=id:u32",
    check = 0xee11_08b6,
    clobbers = "eax, edx, ebx, eflags"
)]
pub fn zone_remove_target(ctx: &mut Ctx, clan: u32, zone: u32, id: u32) {
    let owner = if id & 0x8000 != 0 {
        crate::buildings::owner(ctx, (id & 0x7fff) as u16).0 as u8
    } else {
        records::owner_reg(ctx, id as u16) as u8
    };
    if owner as u32 == clan || id == 0xffff {
        return;
    }
    let z = ai_zone(clan, zone);
    let mut i = 0u32;
    loop {
        let count = z.target_count(ctx) as u32;
        if i as i32 >= count as i32 {
            return;
        }
        if z.target(i).id(ctx) as u32 == id {
            if (i as i32) < count as i32 - 1 {
                let mut j = i;
                while (j as i32) < z.target_count(ctx) as i32 - 1 {
                    let (src, dst) = (z.target(j + 1), z.target(j));
                    for k in 0..2 {
                        let v = src.dwords(ctx, k);
                        dst.set_dwords(ctx, k, v);
                    }
                    j += 1;
                }
            }
            let n = z.target_count(ctx).wrapping_sub(1);
            z.set_target_count(ctx, n);
            return;
        }
        i += 1;
    }
}

/// Guest `0x48873f`: when unit `unit` (not 0xffff) has a target (its word at +0xb8) in the target
/// list of zone `zone` of its owner's clan, takes the value of the unit against that target
/// ([`state::clan_type_byte`]) off the entry's count (word at +2), or clears it when that is more.
#[port(0x48873f, frame = 0x10, abi = "eax=unit:u32, edx=zone:u32", check = 0x0c3d_22ca, clobbers = "eax, edx, eflags")]
pub fn zone_unit_leaves(ctx: &mut Ctx, unit: u32, zone: u32) {
    if unit == 0xffff {
        return;
    }
    let u = unit_rec(ctx, unit);
    let owner = u.owner(ctx) as u32;
    let z = ai_zone(owner, zone);
    let target = u.target(ctx) as u32;
    if target == 0xffff {
        return;
    }
    let mut i = 0u32;
    let mut e = z.target(0);
    loop {
        let count = z.target_count(ctx) as i32;
        if i as i32 >= count {
            return;
        }
        if target as u16 == e.id(ctx) {
            break;
        }
        e = e.offset(1);
        i += 1;
    }
    let id = e.id(ctx) as u32;
    let (this_kind, other) = if id & 0x8000 != 0 {
        (u.kind(ctx) as u32, 0x1a)
    } else {
        let t = unit_rec(ctx, id);
        (u.kind(ctx) as u32, t.kind(ctx) as u32)
    };
    let v = state::clan_type_byte(ctx, this_kind as u8, other as u8) & 0xff;
    let have = e.sent(ctx) as u32;
    if (have as i32) < v as i32 {
        e.set_sent(ctx, 0);
    } else {
        e.set_sent(ctx, (have - v) as u16);
    }
}

/// Guest `0x487eef`: hands the units of the squad of zone `zone` (a record at `z`, its first
/// dword the squad) out against target entry `idx` (8 bytes at +0x10: a word `id`, bit 15 set
/// for a building, and a word of value done so far): units without a target whose reach allows
/// it (the first pass; the second takes any) get the order to attack ([`orders::start_attack`])
/// until the value done reaches what the target needs (a building's progress left, a unit's
/// word at +0x9a). The value done is stored back.
#[port(0x487eef, frame = 0x30, abi = "eax=z:u32, edx=idx:u32", check = 0xb7cb_cbfe, clobbers = "eax, edx, eflags")]
pub fn zone_attack(ctx: &mut Ctx, z: u32, idx: u32) {
    let z = AiZone::from_addr(z);
    let sq = Squad::at(z.squad(ctx));
    if sq.addr == 0 {
        return;
    }
    let first = sq.first_unit(ctx);
    if sq.units(ctx) == 0 || first == 0xffff {
        return;
    }
    let entry = z.target(idx);
    let mut done = entry.sent(ctx) as i32;
    let target = entry.id(ctx) as u32;
    let building = target & 0x8000 != 0;
    let masked = target & 0x7fff;
    let need = if building {
        let b = Building::at(masked);
        (b.progress(ctx) as i32).wrapping_sub(b.alternate_progress(ctx) as i32)
    } else {
        unit_rec(ctx, target).health(ctx) as i32
    };
    let (mode, tgt) = if building { (3u8, masked as u16) } else { (1u8, target as u16) };
    let mut pass = 1i32;
    while pass >= 0 && done < need {
        let mut cur = sq.first_unit(ctx) as u32;
        loop {
            if cur == 0xffff || done >= need {
                pass -= 1;
                break;
            }
            let u = unit_rec(ctx, cur);
            if u.target(ctx) == 0xffff {
                let reach = pass == 0 || orders::in_reach_reg(ctx, cur as u16, mode, tgt) as u8 != 0;
                if reach {
                    let this_kind = u.kind(ctx) as u32;
                    let other = if building { 0x1a } else { unit_rec(ctx, target).kind(ctx) as u32 };
                    let v = (state::clan_type_byte(ctx, this_kind as u8, other as u8) & 0xff) as i32;
                    if v > 0 {
                        done = done.wrapping_add(v);
                        orders::start_attack(ctx, cur as u16, mode, tgt);
                    }
                }
            }
            cur = u.squad_next(ctx) as u32;
        }
    }
    entry.set_sent(ctx, done as u16);
}
