//! The damage a unit takes from an attack (P3-058). Roles of some fields are *unverified*.

use super::building_walk::tile_sound;
use super::walk::{effect, rec};
use crate::ai::planner::unit_event;
use crate::layout::sprites::CLAN_TYPE_BYTES;
use crate::layout::units::{DAMAGE_WEAPON_1D, DAMAGE_WEAPON_1E};
use crate::port::{Ctx, Mem, port};
use crate::research::bonus;
use crate::rules::Fix;
use crate::{buildings, clan_tables, diplomacy, misc};

/// The class of a unit type for armour against weapons of kind 4: 2 for types 3, 0xb to 0x10 and
/// 0x19, 1 for the others up to 0x19; `None` above.
fn armour_class(kind: u8) -> Option<u16> {
    match kind {
        3 | 0xb..=0x10 | 0x19 => Some(2),
        0..=0x19 => Some(1),
        _ => None,
    }
}

/// Whether a unit of type `kind` is a machine: the types that leave metal scraps behind.
fn is_vehicle(kind: u8) -> bool {
    (0xb..=0x11).contains(&kind)
}

/// Guest `0x4502f0`: unit `victim` is hit by `attacker` with an attack of kind `event`; `weapon`
/// refines kind 4. The damage byte is, by kind: 1 a unit hit by a unit (the attacker's byte at
/// +0xf7 plus the table entry of attacker and victim types, the clan table field 5 and, with a
/// unit of the clan near its tile, the captain bonus; tells the AI, 0x48); 3 a building hit
/// (its type value; tells the AI, 0x4c); 4 the damage of weapon 0x1d or 0x1e, divided by 4 for
/// the armoured types; 8 a type table entry; 9 half the victim's value (+0x9a, at least 1);
/// other kinds leave the stale stack byte. Then the victim's armour (+0xf6) and the clan table
/// field 6 of the attacker are taken off (at least 1), the hit sound 1 may start, a set bit 3
/// of +0xdc lowers it once more, and the damage is taken off +0x9a, or when that is not enough
/// the victim dies: a unit-kind 1 attacker of types 0 to 10 or 0x19 gains a rank, a type 1
/// victim shows an effect, the victim is killed ([`super::walk::kill`]) and a grudge is
/// recorded ([`diplomacy::grudge`], event 1 for types 3 and 0xb to 0x11, else 0).
///
/// With fix C48 field 6 is the armour research of the victim's clan and protects its vehicles, and the novas
/// (kind 4, and kind 1 with weapon 0x1d for the unit aimed at) have what the research of the druid's clan
/// adds and lose what the victim's clan is shielded from.
#[port(
    0x4502f0,
    abi = "eax=victim:u16, edx=event:u8, ebx=attacker:u16, ecx=weapon:u8",
    check = 0x2d98_e45a,
    clobbers = "eax, edx, ebx, ecx, eflags"
)]
pub fn apply_hit(ctx: &mut Ctx, victim: u16, event: u8, attacker: u16, weapon: u8) {
    hit(ctx, victim, event, attacker, weapon, true);
}

/// [`apply_hit`]; `learns` is whether a kill is the attacker's own (fix C44: not when the unit that
/// shot is gone and another one has its slot).
pub(super) fn hit(ctx: &mut Ctx, victim: u16, event: u8, attacker: u16, weapon: u8, learns: bool) {
    // Three saved registers and 0x2c bytes of locals.
    ctx.with_stack(0x38, |ctx, base| hit_body(ctx, victim, event, (attacker, learns), weapon, base));
}

fn hit_body(ctx: &mut Ctx, victim: u16, event: u8, (attacker, learns): (u16, bool), weapon: u8, base: u32) {
    let rv = rec(ctx, victim);
    let ra = rec(ctx, attacker);
    let tile = rv.next_tile(ctx);
    // The damage byte (+0x20) and the owner byte (+0x28) stay as the stack had them when no
    // kind sets them (read only where used).
    let mut damage: Option<u8> = None;
    let mut who: Option<u8> = None;
    match event {
        1 => {
            let (vkind, akind) = (rv.kind(ctx), ra.kind(ctx));
            let table = ctx.rd32(CLAN_TYPE_BYTES.get(ctx).wrapping_add(akind as u32 * 4));
            let mut d = ra.damage_bonus(ctx).wrapping_add(ctx.rd8(table.wrapping_add(vkind as u32)));
            let field = clan_tables::entry_field(ctx, ra.owner(ctx), 5, akind, attacker as u32) as u8;
            d = d.wrapping_add(field);
            let near = super::footprint::clan_unit_near(ctx, ra.owner(ctx), ra.next_tile(ctx), 10) & 0xff != 0;
            if near {
                d = d.wrapping_add(ctx.rd8(0x4965ac));
            }
            if weapon == 0x1d {
                // The unit a nova was aimed at takes the druid's blow, as a spell; with fix C49 what those around
                // it take.
                if ctx.rules().has(Fix::C49) {
                    d = DAMAGE_WEAPON_1D.get(ctx);
                }
                d = bonus::nova_damage(ctx, ra.owner(ctx), d as u16) as u8;
                if ctx.rules().has(Fix::C49) && armour_class(vkind) == Some(2) {
                    d /= 4;
                }
                d = bonus::shielded(ctx, rv.owner(ctx), d);
            } else {
                d = d.wrapping_add(bonus::blow_points(ctx, ra.owner(ctx), akind));
            }
            damage = Some(d);
            unit_event(ctx, victim, 0x48, attacker);
            who = Some(ra.owner(ctx));
        }
        3 => {
            let vkind = rv.kind(ctx);
            let bkind = buildings::kind(ctx, attacker) & 0xff;
            damage = Some(buildings::type_value_reg(ctx, bkind, 1, vkind) as u8);
            who = Some(buildings::owner(ctx, attacker).0 as u8);
            unit_event(ctx, victim, 0x4c, attacker);
        }
        4 => {
            if weapon == 0x1d {
                damage = Some(bonus::nova_damage(ctx, ra.owner(ctx), DAMAGE_WEAPON_1D.get(ctx) as u16) as u8);
            } else if weapon == 0x1e {
                damage = Some(DAMAGE_WEAPON_1E.get(ctx));
            }
            let class = armour_class(rv.kind(ctx));
            // A type above 0x19 leaves the two class words as the stack had them.
            let (a, b) = match class {
                Some(c) => (c, c),
                None => (ctx.rd16(base + 0x18), ctx.rd16(base + 0xc)),
            };
            if a == 2 && b == 2 {
                let d = damage.unwrap_or_else(|| ctx.rd8(base + 0x20));
                damage = Some((d as i8 as i32 / 4) as u8);
            }
            damage = damage.map(|d| bonus::shielded(ctx, rv.owner(ctx), d));
            who = Some(ra.owner(ctx));
        }
        8 => {
            let table = ctx.rd32(CLAN_TYPE_BYTES.get(ctx).wrapping_add(0x68));
            damage = Some(ctx.rd8(table.wrapping_add(rv.kind(ctx) as u32)));
        }
        9 => {
            let d = (rv.health(ctx) / 2) as u8;
            damage = Some(if d == 0 { 1 } else { d });
        }
        _ => {}
    }
    let mut damage = damage.unwrap_or_else(|| ctx.rd8(base + 0x20)).wrapping_sub(rv.armour_bonus(ctx));
    if ctx.rules().has(Fix::C48) {
        // The victim's armour, of vehicles only: it takes a hit down to 1, not to nothing.
        if is_vehicle(rv.kind(ctx)) && damage as i8 > 0 {
            let field = clan_tables::entry_field(ctx, rv.owner(ctx), 6, rv.kind(ctx), 0) as u8;
            damage = damage.saturating_sub(field).max(1);
        }
    } else {
        let field = clan_tables::entry_field(ctx, ra.owner(ctx), 6, ra.kind(ctx), damage as u32) as u8;
        damage = damage.wrapping_sub(field);
    }
    if (damage as i8) < 0 {
        damage = 1;
    }
    tile_sound(ctx, victim, rv, 0x100);
    if misc::bits::get_bit(ctx, rv.flags_dc(ctx), 3) != 0 {
        damage = damage.wrapping_sub(1);
    }
    let value = rv.health(ctx);
    if value as i32 > damage as i8 as i32 {
        rv.set_health(ctx, value.wrapping_sub(damage as i8 as i16 as u16));
        return;
    }
    if event == 1 && learns && matches!(ra.kind(ctx), 0..=0xa | 0x19) {
        // The original compares the experience bits plus 10 with 10, which always passes: every
        // kill promotes (the other branch is never taken).
        // PIN: this always-true experience check is kept on purpose (exact behaviour). Review it
        // with the owner when the game-rule decisions come up (after the game is validated on the
        // ported code, as the owner asked); a fix goes behind a `Fix::` id in docs/FIXES.md.
        let xp = ra.rank_value(ctx);
        ra.set_rank_value(ctx, xp & 0xe0);
        super::lifecycle::set_rank(ctx, attacker, (xp >> 5).wrapping_add(1));
    }
    rv.set_health(ctx, 0);
    if rv.kind(ctx) == 1 {
        effect(ctx, 6, tile, 0, [0; 5]);
    }
    super::walk::kill(ctx, victim);
    let vkind = rv.kind(ctx);
    let event = if vkind == 3 || (0xb..=0x11).contains(&vkind) { 1 } else { 0 };
    let who = who.unwrap_or_else(|| ctx.rd8(base + 0x28));
    diplomacy::grudge(ctx, rv.owner(ctx) as u32, who as u32, event);
}
