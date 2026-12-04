//! The multiplayer lobby: DirectPlay session lookups and the mapping between clans and player
//! ids ([`crate::layout::multiplayer`]). Nothing here is reached by the standard scenarios
//! (single player), so the ports are *unverified* beyond the unit tests.

use crate::layout::multiplayer::*;
use crate::layout::players::{CONTROLLER_HUMAN, player};
use crate::port::{Ctx, Mem, port};

/// Guest `0x46c9a8`: returns 0 (a stub: no error).
#[port(0x46c9a8, abi = "-> eax", check = 0x20f3_6a03)]
pub fn no_error(_ctx: &mut Ctx) -> u32 {
    0
}

/// Guest `0x46cda9`: copies the 0x6a dwords of the session block to `dest` and returns 0, or
/// returns [`NO_SESSION`] when there are no remote players ([`REMOTE_COUNT`] is 0).
#[port(0x46cda9, abi = "eax=dest:u32 -> eax", check = 0x958a_b32f, clobbers = "eflags")]
pub fn copy_session(ctx: &mut Ctx, dest: u32) -> u32 {
    if REMOTE_COUNT.get(ctx) == 0 {
        return NO_SESSION;
    }
    for i in 0..0x6a {
        let v = ctx.rd32(SESSION_BLOCK + i * 4);
        ctx.wr32(dest.wrapping_add(i * 4), v);
    }
    0
}

/// The index of the first remote player whose id satisfies `matches`, scanning the first
/// [`REMOTE_COUNT`] entries (the count is signed).
fn find_remote(ctx: &Ctx, matches: impl Fn(u32, u32) -> bool) -> Option<u32> {
    let end = (REMOTE_COUNT.get(ctx) as i32).wrapping_mul(4);
    let mut at = 0i32;
    while at < end {
        let i = at as u32 / 4;
        if matches(REMOTE_IDS.get(ctx, i), REMOTE_HANDLES.get(ctx, i)) {
            return Some(i);
        }
        at += 4;
    }
    None
}

/// Guest `0x46d0e5`: calls the DirectPlay object's method at vtable offset 0x68 with the local
/// player id, the handle of the remote player with id `id` (0 for id 0 or an unknown one), 1,
/// `a` and `b`. The result is ignored.
#[port(0x46d0e5, abi = "eax=id:u32, edx=a:u32, ebx=b:u32", check = 0x4e2f_dfe7, clobbers = "eax, edx, ebx, eflags")]
pub fn send(ctx: &mut Ctx, id: u32, a: u32, b: u32) {
    let handle =
        if id == 0 { 0 } else { find_remote(ctx, |remote, _| remote == id).map_or(0, |i| REMOTE_HANDLES.get(ctx, i)) };
    let (local, object) = (LOCAL_PLAYER_ID.get(ctx), DPLAY_OBJECT.get(ctx));
    crate::video::com(ctx, object, 0x68, &[local, handle, 1, a, b]);
}

/// Guest `0x46d2d5`: the id of the remote player whose handle is the local player id
/// ([`LOCAL_PLAYER_ID`]), or 0.
#[port(0x46d2d5, abi = "-> eax", check = 0x7546_d777, clobbers = "eflags")]
pub fn local_remote_id(ctx: &mut Ctx) -> u32 {
    let local = LOCAL_PLAYER_ID.get(ctx);
    find_remote(ctx, |_, handle| handle == local).map_or(0, |i| REMOTE_IDS.get(ctx, i))
}

/// Guest `0x46d70c`: the first clan 0-3 that is human ([`CONTROLLER_HUMAN`]) and has the player
/// id `net_id`, in AL, or 0xff in AL for none (the rest of EAX is kept).
#[port(0x46d70c, abi = "eax=net_id:u32 -> eax", check = 0x5ec9_dd58, clobbers = "eflags")]
pub fn clan_of_net_id(ctx: &mut Ctx, net_id: u32) -> u32 {
    for clan in 0..4u32 {
        let p = player(ctx, clan);
        if p.controller(ctx) == CONTROLLER_HUMAN && net_id == p.net_id(ctx) {
            return (net_id & !0xff) | clan;
        }
    }
    (net_id & !0xff) | 0xff
}

/// Guest `0x46d75b`: the first human clan 0-3 whose player id is not in the lobby list
/// ([`LOBBY_IDS`], [`LOBBY_COUNT`] entries), in AL, or 0xff in AL for none. The rest of EAX is
/// what the original leaves: the list length with its low byte replaced.
#[port(0x46d75b, abi = "-> eax", check = 0x5b55_3001, clobbers = "eflags")]
pub fn first_free_human(ctx: &mut Ctx) -> u32 {
    let count = LOBBY_COUNT.get(ctx) as i32;
    for clan in 0..4u32 {
        let p = player(ctx, clan);
        if p.controller(ctx) != CONTROLLER_HUMAN {
            continue;
        }
        let mut taken = false;
        for i in 0..count.max(0) as u32 {
            if p.net_id(ctx) == LOBBY_IDS.get(ctx, i) {
                taken = true;
            }
        }
        if !taken {
            return (count.max(0) as u32 & !0xff) | clan;
        }
    }
    0xff
}

/// Guest `0x4695d2`: moves the list cursor ([`LIST_CURSOR`]) by `delta`: 1 raises it unless that
/// would reach [`LIST_LIMIT`], 0xff lowers it unless it is 0, anything else does nothing.
#[port(0x4695d2, abi = "eax=delta:u8", check = 0xb1d4_1ba2, clobbers = "eax, eflags")]
pub fn move_cursor(ctx: &mut Ctx, delta: u8) {
    let at = LIST_CURSOR.get(ctx);
    match delta {
        1 => {
            if at as u32 + 1 != LIST_LIMIT.get(ctx) {
                LIST_CURSOR.set(ctx, at.wrapping_add(1));
            }
        }
        0xff if at != 0 => LIST_CURSOR.set(ctx, at - 1),
        _ => {}
    }
}

/// Guest `0x45ec9f`: when the selection byte is set, sets word `+0xc` of the record block at
/// `RECORD_PTRS[index]` to 1 and sends that block with [`send`] (id 0, size 0x10). `index` is AL.
#[port(0x45ec9f, abi = "eax=index:u8", check = 0xddbb_ed35, clobbers = "eax, eflags")]
pub fn send_record_flag(ctx: &mut Ctx, index: u8) {
    if crate::misc::selection(ctx) != 0 {
        let record = ctx.rd32(crate::layout::sprites::RECORD_PTRS + index as u32 * 4);
        ctx.wr32(record + 0xc, 1);
        send(ctx, 0, record, 0x10);
    }
}

#[cfg(test)]
mod tests;
