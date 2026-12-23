//! What happens to a building when it changes (P3-045): the sounds of its states, the building
//! of its group list, a finished construction, and the removal of a building (its units sent out,
//! its mark on the map lifted). Roles of some fields are *unverified*.

use crate::buildings::area::{self, paint_footprint, view_distance_score};
use crate::buildings::status;
use crate::buildings::{eject, lifecycle, sites, training};
use crate::groups;
use crate::layout::buildings::{Building, BuildingType, CLAN_BUILDING, UNAFFORDED_A};
use crate::layout::units::LIST_OWNER;
use crate::map::scan;
use crate::port::{Ctx, Mem, port};
use crate::rules::Fix;
use crate::sound;
use crate::units::lifecycle::teleport;

/// The sound bank ids of [`sound::start_in_bank`] used here.
const BANK_B: u32 = 0x42;

/// Index word of the channel a building keeps at +0x100 (-1: none).
fn channel_free(ctx: &Ctx, b: u32) -> bool {
    ctx.rd32(b.wrapping_add(0x100)) == u32::MAX
}

/// Starts the sound `key` of `bank` for the building record `b` when it has no channel, with the
/// volume `volume`; `words` is how many words the original had pushed when it made the call.
fn start_for(ctx: &mut Ctx, bank: u32, key: u32, b: u32, volume: u32, words: u32) {
    // The frame below the pushed volume and the return address.
    ctx.with_stack(4 * (words - 1), |ctx, _| {
        sound::start_in_bank(ctx, bank, key, b.wrapping_add(0x100), 0, volume);
    });
}

/// Guest `0x41a1ac`: releases the channel of building `id` and starts the sound of its change
/// `kind` (0-6; larger numbers keep `edx` as the key part) in the first bank: the key holds the
/// pair of words picked by the change (a table of seven) in its second and third bytes. The
/// channel index is the building's (+0x100). `ebx` is the caller's: its low byte goes to the
/// start as the mix byte.
#[port(
    0x41a1ac,
    abi = "eax=id:u16, edx=kind:u16, ebx=ebx:u32",
    check = 0x0ac2_10f4,
    clobbers = "eax, edx, ebx, eflags"
)]
pub fn change_sound(ctx: &mut Ctx, id: u16, kind: u16, ebx: u32) {
    let b = Building::at(id as u32).addr;
    // Two saved registers and the return address of the call.
    ctx.with_stack(0x8, |ctx, _| sound::release_channel_at_jump(ctx, b.wrapping_add(0x100)));
    let (hi, lo) = match kind {
        0 => (0, 0),
        1 => (1, 3),
        2 => (2, 0),
        3 => (1, 0),
        4 => (1, 1),
        5 => (2, 1),
        6 => (2, 2),
        _ => (0, kind),
    };
    let key = (lo as u32) << 8 | (hi as u32) << 16;
    // Two saved registers; the call pushes the volume and its return address.
    ctx.with_stack(0x8, |ctx, _| {
        sound::start_in_bank(ctx, 0x41, key, b.wrapping_add(0x100), ebx & 0xff, 0x100);
    });
}

/// Whether the group list at `b` + 0xc of building `id` holds what lets it count as occupied:
/// for a type 0x15 a unit of an ordinary type, for a type 2 the same or else one unit of type 9,
/// for the others one unit of type 9. `words` is how many words the caller had pushed.
pub(crate) fn occupied(ctx: &mut Ctx, b: u32, kind: u8, words: u32) -> bool {
    let list = b.wrapping_add(0xc);
    ctx.with_stack(4 * words, |ctx, _| {
        if kind == 0x15 {
            return groups::has_plain_unit(ctx, list) & 0xff != 0;
        }
        if kind == 2 && groups::has_plain_unit(ctx, list) & 0xff != 0 {
            return true;
        }
        groups::count_matching(ctx, list, 1, 9) & 0xffff != 0
    })
}

/// Guest `0x41b673`: a building of type 0xc becomes the building of its clan; any other that is in
/// use and is occupied ([`occupied`]) does as well, and for the clan being played, when it has no
/// channel yet, plays the sound 8 of the second bank at the volume of its distance to the view.
#[port(0x41b673, abi = "eax=id:u16", check = 0xb627_aef5, clobbers = "eax, eflags")]
pub fn claim_clan_slot(ctx: &mut Ctx, id: u16) {
    let rec = Building::at(id as u32);
    let b = rec.addr;
    let kind = ctx.rd8(b.wrapping_add(8));
    if kind == 0xc {
        let owner = ctx.rd8(b.wrapping_add(4));
        CLAN_BUILDING.set(ctx, owner as u32, id);
        return;
    }
    if ctx.rd8(b.wrapping_add(5)) == 0 {
        return;
    }
    if !occupied(ctx, b, ctx.rd8(b.wrapping_add(8)), 4) {
        return;
    }
    let owner = ctx.rd8(b.wrapping_add(4));
    CLAN_BUILDING.set(ctx, owner as u32, id);
    if ctx.rd8(b.wrapping_add(4)) == LIST_OWNER.get(ctx) {
        let score = ctx.with_stack(0x10, |ctx, _| view_distance_score(ctx, id));
        if channel_free(ctx, b) {
            let key = (ctx.rd8(b.wrapping_add(8)) as u32) << 16 | 0x800;
            start_for(ctx, BANK_B, key, b, score, 5);
        }
    }
}

/// Plays the sound `sound_key` (a type in the third byte, `code` in the second) of the second
/// bank for the building `id` when it belongs to the clan being played and has no channel.
/// `words` is how many words the original had pushed.
fn play_for_owner(ctx: &mut Ctx, id: u16, code: u32, words: u32) {
    let b = Building::at(id as u32).addr;
    if ctx.rd8(b.wrapping_add(4)) == LIST_OWNER.get(ctx) {
        let score = ctx.with_stack(4 * words, |ctx, _| view_distance_score(ctx, id));
        if channel_free(ctx, b) {
            let key = (ctx.rd8(b.wrapping_add(8)) as u32) << 16 | code;
            start_for(ctx, BANK_B, key, b, score, words + 1);
        }
    }
}

/// Guest `0x41cec4`: lowers the word at +6 of building `id` by 2 (to 0 when below 2), then plays
/// the sound 0x25 for the clan being played ([`play_for_owner`]).
#[port(0x41cec4, abi = "eax=id:u16", check = 0x7f2c_8300, clobbers = "eax, eflags")]
pub fn lower_alternate_progress(ctx: &mut Ctx, id: u16) {
    let b = Building::at(id as u32).addr;
    let v = ctx.rd16(b.wrapping_add(6));
    ctx.wr16(b.wrapping_add(6), v.saturating_sub(2));
    play_for_owner(ctx, id, 0x2500, 3);
}

/// Guest `0x41cf59`: advances the construction of building `id` by 2 (the word at +0xa), plays
/// the sound 0x25 for the clan being played ([`play_for_owner`]), and once the progress reaches
/// the type's build time finishes it: the state (+5) becomes 5 and the progress is clamped to the
/// time; a type 0x11 is refreshed ([`status::refresh`], with `eax` as it was in `edi`), a type 9
/// refreshes the neighbour masks of its tile; its footprint is then painted.
#[port(0x41cf59, abi = "eax=eax:u32", check = 0x0074_c10d, clobbers = "eax, eflags")]
pub fn advance_construction(ctx: &mut Ctx, eax: u32) {
    let id = eax as u16;
    let b = Building::at(id as u32).addr;
    let p = ctx.rd16(b.wrapping_add(0xa)).wrapping_add(2);
    ctx.wr16(b.wrapping_add(0xa), p);
    play_for_owner(ctx, id, 0x2500, 5);
    let kind = ctx.rd8(b.wrapping_add(8));
    let time = BuildingType::at(kind as u32).build_time(ctx);
    if ctx.rd16(b.wrapping_add(0xa)) < time {
        return;
    }
    ctx.wr8(b.wrapping_add(5), 5);
    let kind = ctx.rd8(b.wrapping_add(8));
    ctx.wr16(b.wrapping_add(0xa), time);
    // Five saved registers and the return address of each call.
    ctx.with_stack(0x14, |ctx, _| {
        if kind == 0x11 {
            status::refresh(ctx, id, eax);
        } else if kind == 9 {
            let tile = ctx.rd16(b.wrapping_add(2));
            area::refresh_neighbour_masks(ctx, tile);
        }
        paint_footprint(ctx, id, 1);
    });
}

/// The radius of the area a building of type `kind` watches (the one `0x41cc70` uses), or the
/// word left in the frame for a type above 0x15 (`stale`).
fn watch_radius(kind: u8, stale: u16) -> u16 {
    match kind {
        0 => 0x14,
        2 => 0xa,
        4 => 5,
        0xa | 0xb => 7,
        0x11 | 0x13 | 0x15 => 4,
        1 | 3 | 5..=8 | 0xd..=0x10 | 0x12 | 0x14 | 9 | 0xc => 8,
        _ => stale,
    }
}

/// Guest `0x41dde0`: removes building `id`. A type 0xc is left as it is. A type 5 or 8 with
/// exactly one unit of type 9 in its group list and not idle (state 4), or with a charge, and a
/// type 0xe likewise (for a type 0xe also marking its clan in the first unaffordable table),
/// give up at once with 0xffff. Else the units inside leave: a type 0x13 sends them one by one
/// ([`training::send_group_unit`]), a type 0x15 puts each on a free tile near it (or back in the
/// list), the others eject them ([`eject::eject_units`]). While the building is occupied
/// ([`occupied`]) it stays; else (but for types 9 and 0xc) the fog around it is unwatched, the
/// building counted out, types 1, 2 and 5 have their task fields cleared, the clan's building slot
/// is emptied, the owner becomes 200, the footprint is painted and the clan being played hears
/// a sound: the original compares it with the new owner, 200, so nobody does; with fix C34 it is
/// the clan that had the building, and the sound plays beside the one the building is making (the click
/// that selected it), unless the building is coming down. Returns the last value the removal of units left in `edi` (0xffff when it sent none).
#[port(0x41dde0, abi = "eax=eax:u32 -> eax", check = 0x1062_8143, clobbers = "eflags")]
pub fn remove_building(ctx: &mut Ctx, eax: u32) -> u32 {
    // Five saved registers, 0x18 bytes of locals and the pushed `eax`.
    ctx.with_stack(0x2c, |ctx, frame| {
        let id = eax as u16;
        let b = Building::at(id as u32).addr;
        let mut edi = 0xffffu32;
        let kind = ctx.rd8(b.wrapping_add(8));
        if kind == 0xc {
            return edi;
        }
        // One call frame below the locals.
        let n = ctx.with_stack(4, |ctx, _| groups::count_matching(ctx, b.wrapping_add(0xc), 1, 9)) & 0xffff;
        if n == 1 {
            let state = ctx.rd8(b.wrapping_add(5));
            let idle = |ctx: &Ctx| ctx.rd8(b.wrapping_add(0x76)) == 0 && ctx.rd8(b.wrapping_add(0x75)) == 0;
            match kind {
                5 | 8 if state == 4 || !idle(ctx) => return 0xffff,
                0xe if state == 4 || !idle(ctx) => {
                    let owner = ctx.rd8(b.wrapping_add(4));
                    UNAFFORDED_A.set(ctx, owner as u32, 1);
                    return 0xffff;
                }
                _ => {}
            }
        }
        let list = b.wrapping_add(0xc);
        let kind = ctx.rd8(b.wrapping_add(8));
        if kind == 0x13 {
            while ctx.with_stack(4, |ctx, _| groups::has_plain_unit(ctx, list)) & 0xff != 0 {
                edi = ctx.with_stack(4, |ctx, _| training::send_group_unit(ctx, id, edi));
            }
        } else if kind == 0x15 {
            let len = ctx.with_stack(4, |ctx, _| groups::len(ctx, list));
            let mut i = 0u32;
            while (i as u16) < len {
                let slot = ctx.with_stack(4, |ctx, _| groups::remove_at(ctx, list, 0));
                ctx.wr32(frame.wrapping_add(0x18), slot as u32);
                if slot != 0xffff {
                    let tile = ctx.with_stack(4, |ctx, _| sites::free_tile(ctx, id, slot)) as u16;
                    if tile == 0xffff {
                        ctx.with_stack(4, |ctx, _| groups::add(ctx, list, 1, slot));
                    } else {
                        ctx.with_stack(4, |ctx, _| teleport(ctx, slot, tile));
                    }
                }
                i += 1;
            }
            edi = ctx.rd32(frame.wrapping_add(0x18));
        } else {
            edi = ctx.with_stack(4, |ctx, _| eject::eject_units(ctx, id, b, edi));
        }
        let kind = ctx.rd8(b.wrapping_add(8));
        if occupied(ctx, b, kind, 1) {
            return edi;
        }
        let kind = ctx.rd8(b.wrapping_add(8));
        if kind != 9 && kind != 0xc {
            let radius = watch_radius(kind, ctx.rd16(frame.wrapping_add(0x14)));
            let owner = ctx.rd8(b.wrapping_add(4));
            ctx.with_stack(4, |ctx, _| {
                let centre = area::occupied_centre(ctx, id) as u16;
                scan::unwatch_disc(ctx, centre, radius as u32, owner);
            });
        }
        let owner = ctx.rd8(b.wrapping_add(4));
        ctx.with_stack(4, |ctx, _| lifecycle::count_out(ctx, id, owner));
        let kind = ctx.rd8(b.wrapping_add(8));
        if kind != 0 && (kind < 3 || kind == 5) {
            ctx.wr16(b.wrapping_add(0x78), 0xffff);
            ctx.wr8(b.wrapping_add(0x7b), 0xff);
            ctx.wr16(b.wrapping_add(0x7c), 0);
            ctx.wr16(b.wrapping_add(0x7e), 0);
            ctx.wr16(b.wrapping_add(0x86), 0xffff);
            if ctx.rd8(b.wrapping_add(8)) != 0x14 {
                ctx.wr16(b.wrapping_add(0x80), 0);
                ctx.wr16(b.wrapping_add(0x82), 0);
            }
            ctx.wr8(b.wrapping_add(0x74), 0);
            ctx.wr32(b.wrapping_add(0x8c), 0);
            if ctx.rd8(b.wrapping_add(5)) != 3 {
                ctx.wr8(b.wrapping_add(5), 5);
            }
        }
        let owner = ctx.rd8(b.wrapping_add(4));
        CLAN_BUILDING.set(ctx, owner as u32, 0xffff);
        ctx.wr8(b.wrapping_add(4), 200);
        ctx.with_stack(4, |ctx, _| paint_footprint(ctx, id, 1));
        // The owner is now 200, so only a clan numbered 200 hears it without the fix.
        let hearer = if ctx.rules().has(Fix::C34) { owner } else { ctx.rd8(b.wrapping_add(4)) };
        if LIST_OWNER.get(ctx) == hearer {
            let score = ctx.with_stack(4, |ctx, _| view_distance_score(ctx, id));
            let index_at = if channel_free(ctx, b) {
                Some(b.wrapping_add(0x100))
            } else if ctx.rules().has(Fix::C34) && ctx.rd8(b.wrapping_add(5)) != 3 {
                sound::free_extra_index(ctx)
            } else {
                None
            };
            if let Some(at) = index_at {
                let key = (ctx.rd8(b.wrapping_add(8)) as u32) << 16 | 0x2600;
                ctx.with_stack(4, |ctx, _| {
                    sound::start_in_bank(ctx, BANK_B, key, at, 0, score);
                });
            }
        }
        edi
    })
}
