//! The multiplayer command exchange: the loop that waits for the other players' record blocks
//! (`0x45ea7c`) and the dispatch of a received command block (`0x45edc0`). *Unverified*: the
//! single-player scenarios never run them.
//!
//! Each clan has a record block of five words and a dword at `RECORD_PTRS[clan]`
//! ([`RECORD_PTRS`]): word 0 is the command, words 1 to 4 its arguments, the dword at `+0xc` a
//! "block present" flag.

use super::copy_session;
use super::session::receive;
use crate::layout::multiplayer::{
    ALL_RECEIVED, DPLAY_OBJECT, INCOMING_BUFFER, INCOMING_SIZE, LOBBY_COUNT, RECORD_RECEIVED, RECV_LEFT, RECV_LOST,
    RECV_NO_DATA, RECV_UNKNOWN,
};
use crate::layout::sprites::RECORD_PTRS;
use crate::layout::units::LIST_OWNER;
use crate::port::{Ctx, Mem, port};
use crate::{buildings, diplomacy, lists, memory, misc, players, screen, trade, units};

/// Where the session block is copied when a player left (the same block `0x467f16` fills).
pub(super) const SESSION_COPY: u32 = 0x4e3924;
/// The size of a record block copied from the receive buffer.
const RECORD_SIZE: u32 = 0x10;

/// The record block of `clan` (`RECORD_PTRS[clan]`, read each time it is used).
fn record(ctx: &Ctx, clan: u8) -> u32 {
    ctx.rd32(RECORD_PTRS + clan as u32 * 4)
}

/// Copies `n` bytes from `from` to `to`, upwards (dwords, then the 0-3 bytes left).
fn copy_forward(ctx: &mut Ctx, from: u32, to: u32, n: u32) {
    for i in 0..n {
        let b = ctx.rd8(from.wrapping_add(i));
        ctx.wr8(to.wrapping_add(i), b);
    }
}

/// Guest `0x45ea7c`: in a multiplayer game ([`misc::selection`] set; with fix C15 also a
/// DirectPlay object, which a lost session earlier in the tick released), reads `timeGetTime`
/// (unused) and then receives messages into [`INCOMING_BUFFER`] until the record block of `clan`
/// is present (its `+0xc` dword not 0) and the last message did not ask to go on. By the result
/// of [`receive`]:
/// * 0, a player's message: its first 0x10 bytes become the record block of the sender's clan
///   ([`super::clan_of_net_id`], low byte, 0xff when unknown, used as is), marked received;
/// * [`RECV_UNKNOWN`], while [`ALL_RECEIVED`] is 0: when the received count is the lobby count
///   less one, sets [`ALL_RECEIVED`], else goes on;
/// * [`RECV_LEFT`]: copies the session, then the first free human clan
///   ([`super::first_free_human`]) gets a fresh player record (no controller), its received
///   mark cleared, its command words cleared and its flag set to 2;
/// * [`RECV_LOST`]: back to screen 2 ([`screen::change::set_screen`]); with fix C15 for the
///   local player, and the wait ends (the original asks for clan 0 and goes on receiving);
/// * [`RECV_NO_DATA`]: the buffer is replaced by one of the size the receive left (the old
///   contents, at their old size, copied in even when the new one is smaller) and goes on.
///
/// Then clears the flag of `clan`'s block. `edi` is the default result of [`receive`]; the
/// original leaves the last copy's destination there, which the next receive passes on.
#[port(0x45ea7c, abi = "eax=clan:u8, edi=edi:u32", check = 0x4ab0_a2b6, clobbers = "eax, eflags")]
pub fn await_records(ctx: &mut Ctx, clan: u8, mut edi: u32) {
    // The frame: 6 saved registers and 0x10 bytes of locals: the sender's id, the buffer size,
    // `clan` and the go-on byte (0xff to go on).
    ctx.with_stack(0x28, |ctx, esp| {
        ctx.wr8(esp + 8, clan);
        if misc::selection(ctx) == 0 {
            return;
        }
        // Fix C15: the session was lost earlier in this tick (no DirectPlay object left).
        if DPLAY_OBJECT.get(ctx) == 0 {
            return;
        }
        let _ = ctx.host().win32.time_get_time();
        loop {
            let mut go_on: u8 = 0;
            ctx.wr8(esp + 0xc, go_on);
            let size = INCOMING_SIZE.get(ctx);
            ctx.wr32(esp + 4, size);
            let buffer = INCOMING_BUFFER.get(ctx);
            let r = receive(ctx, buffer, esp + 4, esp, edi);
            match r {
                0 => {
                    let id = ctx.rd32(esp);
                    let from = super::clan_of_net_id(ctx, id) as u8;
                    go_on = from;
                    let src = INCOMING_BUFFER.get(ctx);
                    let dest = record(ctx, from);
                    RECORD_RECEIVED.set(ctx, from as u32, 1);
                    copy_forward(ctx, src, dest, RECORD_SIZE);
                    edi = dest;
                }
                RECV_UNKNOWN if ALL_RECEIVED.get(ctx) == 0 => {
                    let got = (0..4).filter(|&i| RECORD_RECEIVED.get(ctx, i) != 0).count() as u32;
                    if got == LOBBY_COUNT.get(ctx).wrapping_sub(1) {
                        go_on = clan;
                        ALL_RECEIVED.set(ctx, 1);
                    } else {
                        go_on = 0xff;
                    }
                }
                RECV_LEFT => {
                    copy_session(ctx, SESSION_COPY);
                    let free = super::first_free_human(ctx) as u8;
                    go_on = free;
                    players::init_record(ctx, free, 0);
                    RECORD_RECEIVED.set(ctx, free as u32, 0);
                    for k in 0..5 {
                        let block = record(ctx, free);
                        ctx.wr16(block + k * 2, 0);
                    }
                    let block = record(ctx, free);
                    ctx.wr32(block + 0xc, 2);
                }
                RECV_LOST => {
                    // Fix C15 (host, docs/FIXES.md): the original switches clan 0's screen (the
                    // joiner's stays) and waits on: the host then receives from the object the
                    // switch released (fault at 0x46ceaa), the joiner waits forever. Here the
                    // local player goes back to screen 2 and the wait ends.
                    let owner = LIST_OWNER.get(ctx);
                    screen::change::set_screen(ctx, owner, 2);
                    return;
                }
                RECV_NO_DATA => {
                    let new_size = ctx.rd32(esp + 4);
                    let block = memory::alloc_locked(ctx, new_size);
                    let (old_size, old) = (INCOMING_SIZE.get(ctx), INCOMING_BUFFER.get(ctx));
                    copy_forward(ctx, old, block, old_size);
                    edi = block;
                    memory::free_locked(ctx, INCOMING_BUFFER.get(ctx));
                    INCOMING_BUFFER.set(ctx, block);
                    INCOMING_SIZE.set(ctx, new_size);
                    go_on = 0xff;
                }
                _ => {}
            }
            ctx.wr8(esp + 0xc, go_on);
            let block = record(ctx, clan);
            if ctx.rd32(block + 0xc) != 0 && go_on != 0xff {
                ctx.wr32(block + 0xc, 0);
                return;
            }
        }
    });
}

/// Guest `0x45edc0`: carries out the command in the record block of `clan` (word 0, 1 to 0x27;
/// any other does nothing) with its arguments (the low byte or the word at `+2`, `+4`, `+6`,
/// `+8`), then clears the five words. Command 0xd goes to screen 0x10 only when `clan` is the
/// [`LIST_OWNER`].
#[port(0x45edc0, abi = "eax=clan:u8", check = 0xce6b_79c6, clobbers = "eax, eflags")]
pub fn run_command(ctx: &mut Ctx, clan: u8) {
    // The frame: 4 saved registers and one dword local (`clan`).
    ctx.with_stack(0x14, |ctx, esp| {
        {
            ctx.wr8(esp, clan);
            // The arguments, read from the block as it is when the case reads them.
            let b = |ctx: &Ctx, off: u32| ctx.rd8(record(ctx, clan) + off);
            let w = |ctx: &Ctx, off: u32| ctx.rd16(record(ctx, clan) + off);
            let fields = |ctx: &mut Ctx| {
                let (a, bb, c) = (b(ctx, 4), w(ctx, 6), b(ctx, 8));
                lists::walk::set_fields_all(ctx, clan, a, bb, c);
            };
            use units::squad_orders as squad;
            let command = w(ctx, 0);
            // Fix C57: what it names is not what was clicked.
            let done = super::newborn::is_named(ctx, clan, command, |c| [w(c, 2), w(c, 4), w(c, 6)]);
            // Fix C53: the orders of the barter screen are for the barter the player is in.
            let done = done
                || trade::network::on(ctx) && {
                    let words = [w(ctx, 2), w(ctx, 4), w(ctx, 6)];
                    trade::network::run(ctx, clan, command, words)
                };
            // Fix C54.
            let done = done || buildings::rally::run(ctx, clan, command, |c| [w(c, 2), w(c, 4), w(c, 6)]);
            // Fix C55: the game has moved since the click.
            let ahead = super::ahead::on(ctx);
            let done = done
                || ahead && {
                    let words = [w(ctx, 2), w(ctx, 4), w(ctx, 6), w(ctx, 8)];
                    !super::stale::holds(ctx, clan, command, words)
                };
            // Fix C56; after the look at C55's, for the original's order of a unit is a queue's too.
            let done = done || buildings::queue::run(ctx, clan, command, |c| [w(c, 2), w(c, 4), w(c, 6)]);
            match if done { 0 } else { command } {
                0x1 => {
                    lists::leave_all_of(ctx, clan);
                    buildings::clear_selected(ctx, clan);
                    let (y, x) = (w(ctx, 4), w(ctx, 2));
                    units::select::select_in_rect(ctx, clan, x, y);
                }
                0x2 => {
                    lists::leave_all_of(ctx, clan);
                    buildings::clear_selected(ctx, clan);
                    let id = w(ctx, 2);
                    buildings::events::claim_clan_slot(ctx, id);
                }
                0x3 => {
                    lists::leave_all_of(ctx, clan);
                    buildings::clear_selected(ctx, clan);
                }
                0x4 => {
                    let (tile, kind) = (w(ctx, 4), b(ctx, 2));
                    squad::order_build(ctx, clan, kind, tile);
                }
                0x5 => {
                    let tile = w(ctx, 2);
                    squad::order_send_to(ctx, clan, tile);
                }
                0x6 => {
                    let tile = w(ctx, 2);
                    squad::order_state_5_below(ctx, clan, tile);
                    fields(ctx);
                }
                0x7 => {
                    let tile = w(ctx, 2);
                    squad::order_state_5(ctx, clan, tile);
                    fields(ctx);
                }
                0x8 => {
                    let tile = w(ctx, 2);
                    squad::order_state_12(ctx, clan, tile);
                    fields(ctx);
                }
                0x9 => {
                    // The original also passes the byte at `+8` in ECX, which the callee ignores.
                    let (target, mode, slot) = (b(ctx, 6), b(ctx, 4), w(ctx, 2));
                    units::gather::group_command(ctx, slot, mode, target as u16);
                }
                0xa => {
                    let id = w(ctx, 2);
                    buildings::lifecycle::collapse(ctx, id, clan);
                    // Fix C55: done by the click on the player's machine alone without it.
                    if ahead {
                        buildings::clear_selected(ctx, clan);
                    }
                }
                0xb => {
                    let value = b(ctx, 2);
                    lists::tag_listed_units(ctx, clan, value);
                }
                0xc => {
                    buildings::clear_selected(ctx, clan);
                    lists::leave_all_of(ctx, clan);
                    let tag = b(ctx, 2);
                    squad::collect_list(ctx, clan, tag);
                }
                0xd => {
                    if clan == LIST_OWNER.get(ctx) {
                        screen::change::set_screen(ctx, clan, 0x10);
                    }
                }
                0xe => {
                    if buildings::selected(ctx, clan) == 0xffff {
                        let (target, mode) = (w(ctx, 4), b(ctx, 2));
                        squad::order_attack(ctx, clan, mode, target);
                    } else {
                        let (target, tag) = (w(ctx, 4), b(ctx, 2));
                        buildings::set_target(ctx, clan, tag, target);
                    }
                }
                0xf => buildings::roster::demote_building(ctx, clan),
                0x10 => match w(ctx, 2) {
                    1 => {
                        let target = w(ctx, 4);
                        squad::order_state_13(ctx, clan, target);
                    }
                    3 => {
                        let building = w(ctx, 4);
                        squad::order_enter_building(ctx, clan, building);
                    }
                    _ => {}
                },
                0x11 => {
                    let kind = b(ctx, 2);
                    buildings::orders::order_unit(ctx, kind, clan);
                }
                0x12 => {
                    let tile = w(ctx, 2);
                    squad::order_state_10(ctx, clan, tile);
                }
                0x13 => {
                    let target = w(ctx, 2);
                    squad::order_state_14(ctx, clan, target);
                    fields(ctx);
                }
                0x14 => {
                    let (target, mode) = (b(ctx, 4), b(ctx, 2));
                    squad::order_state_f(ctx, clan, mode, target as u16);
                }
                0x15 => {
                    let building = w(ctx, 2);
                    lists::walk::enter_changed(ctx, clan, building);
                }
                0x16 => {
                    let (target, mode, value) = (w(ctx, 6), b(ctx, 4), b(ctx, 2));
                    lists::walk::start_first_type_4(ctx, clan, value, mode, target);
                }
                0x17 => {
                    let other = b(ctx, 2);
                    trade::swap::finish(ctx, clan, other);
                }
                0x18 => trade::reset_partner(ctx, clan),
                0x19 => trade::hand_over_offered_units(ctx, clan),
                0x1a => {
                    let (item, mode) = (b(ctx, 4), b(ctx, 2));
                    trade::flow::pick_add(ctx, clan, mode, item);
                }
                0x1b => {
                    let n = b(ctx, 2);
                    trade::take_offered(ctx, clan, n);
                }
                0x1c => {
                    let n = b(ctx, 2);
                    trade::take_wanted(ctx, clan, n);
                }
                0x1d => {
                    let other = b(ctx, 2);
                    squad::toggle_ally(ctx, clan, other);
                }
                0x1e => misc::bits::noop_4611e5(ctx),
                0x1f => {
                    let side = b(ctx, 2);
                    trade::set_side(ctx, clan, side);
                }
                0x20 => {
                    let tile = w(ctx, 2);
                    lists::walk::send_type_0e(ctx, clan, tile);
                }
                0x21 => {
                    let id = w(ctx, 2);
                    buildings::events::remove_building(ctx, id as u32);
                }
                0x22 => {
                    let (kind, building) = (b(ctx, 6), b(ctx, 4));
                    squad::order_theft(ctx, clan, building as u16, kind);
                }
                0x23 => {
                    let section = b(ctx, 2);
                    buildings::upkeep::start_section(ctx, clan, section);
                }
                0x24 => {
                    buildings::clear_selected(ctx, clan);
                    let slot = w(ctx, 2);
                    lists::walk::add_to_list(ctx, slot, clan);
                }
                0x25 => units::lifecycle::flee_clan_workers(ctx, clan),
                0x26 => {
                    let (other, first) = (b(ctx, 4), b(ctx, 2));
                    diplomacy::make_allies(ctx, first, other);
                }
                0x27 => {
                    let arg = w(ctx, 2);
                    buildings::pass::storage_ended(ctx, clan, arg);
                }
                _ => {}
            }
            for k in 0..5 {
                let block = record(ctx, clan);
                ctx.wr16(block + k * 2, 0);
            }
        }
    });
}
