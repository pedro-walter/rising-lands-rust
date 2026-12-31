//! DirectPlay session handling of the multiplayer lobby: joining a session, creating the local
//! player, leaving, receiving a message, and the callbacks DirectPlay is given. Nothing here is
//! reached by the standard scenarios (single player), so the ports are *unverified* beyond the
//! unit tests.

use crate::crt::string::{memset, strncpy};
use crate::layout::multiplayer::*;
use crate::port::{Ctx, Mem, port};

/// `Open`'s flag to join a session (`DPOPEN_JOIN`).
const OPEN_JOIN: u32 = 1;

/// Copies the 16 bytes (a GUID) at `from` to `to`.
fn copy_guid(ctx: &mut Ctx, from: u32, to: u32) {
    for i in 0..4 {
        let v = ctx.rd32(from.wrapping_add(i * 4));
        ctx.wr32(to.wrapping_add(i * 4), v);
    }
}

/// Guest `0x46cbc6`: joins session number `index` of the records at `table` (0x1a8 bytes each,
/// the name first; the instance ids are in [`SESSION_GUIDS`]). A session description (0x50 bytes
/// with the instance id and the application id) is given to `Open` (vtable +0x60, flags 1); the
/// error code is answered when it fails. Otherwise the instance id becomes
/// [`OWN_SESSION_GUID`], the session block is cleared and filled with the session's name (at
/// most 0x7f bytes), [`SESSION_OPEN`] is set and 0 is answered.
#[port(0x46cbc6, abi = "eax=table:u32, edx=index:u32 -> eax", check = 0x7bcb_6d8a, clobbers = "edx, eflags")]
pub fn join(ctx: &mut Ctx, table: u32, index: u32) -> u32 {
    // The frame: 5 saved registers, 0x50 bytes of description and the saved table pointer.
    ctx.with_stack(0x68, |ctx, esp| {
        ctx.wr32(esp, table);
        let desc = esp + 4;
        memset(ctx, desc, 0, 0x50);
        ctx.wr32(desc, 0x50);
        let guid = SESSION_GUIDS.wrapping_add(index << 4);
        copy_guid(ctx, guid, desc + 8);
        copy_guid(ctx, APPLICATION_GUID, desc + 0x18);
        let object = super::object(ctx);
        let r = super::open(ctx, object, desc, OPEN_JOIN);
        if r != 0 {
            return r;
        }
        copy_guid(ctx, guid, OWN_SESSION_GUID);
        memset(ctx, SESSION_BLOCK, 0, 0x1a8);
        let name = table.wrapping_add(index.wrapping_mul(SESSION_RECORD));
        strncpy(ctx, SESSION_BLOCK, name, 0x7f);
        SESSION_OPEN.set(ctx, 1);
        0
    })
}

/// Guest `0x46cc70`: creates the local player named `name`: `CreatePlayer` (vtable +0x18, a name
/// description of 0x10 bytes) answers its id, which becomes [`LOCAL_PLAYER_ID`] and the first
/// entry of [`REMOTE_HANDLES`] and [`REMOTE_IDS`]'s handle, and the name goes to the first slot
/// of [`REMOTE_NAMES`]. Then the session description is read back (`GetSessionDesc`, +0x58) to
/// get the number of players in [`REMOTE_COUNT`] and the instance id, and the players are listed
/// (`EnumPlayers`, +0x30, callback [`REMOTE_PLAYER_CALLBACK`], through
/// [`dplay_calls`](super::dplay_calls)) before [`LOCAL_CREATED`] is set. The first failing call's error code is answered, else 0.
#[port(0x46cc70, abi = "eax=name:u32 -> eax", check = 0xc11b_a7a5, clobbers = "eflags")]
pub fn create_local_player(ctx: &mut Ctx, name: u32) -> u32 {
    // The frame: 5 saved registers and 0xec bytes of locals.
    ctx.with_stack(0x100, |ctx, esp| {
        let dpname = esp + 0xd4;
        memset(ctx, dpname, 0, 0x10);
        ctx.wr32(dpname, 0x10);
        ctx.wr32(dpname + 8, name);
        let id_out = esp + 0xe4;
        let object = super::object(ctx);
        ctx.push_residue(&[object, id_out, dpname, 0, 0, 0, 0]);
        let short = ctx.host_cstr(name);
        let (r, made) = ctx.host().dplay.create_player(object, &short);
        if r != 0 {
            return r;
        }
        ctx.host_wr_bytes(id_out, &made.to_le_bytes());
        let id = ctx.rd32(id_out);
        LOCAL_PLAYER_ID.set(ctx, id);
        REMOTE_HANDLES.set(ctx, 0, id);
        memset(ctx, REMOTE_NAMES, 0, 0x3f);
        strncpy(ctx, REMOTE_NAMES, name, 0x3f);
        memset(ctx, esp, 0, 0xd4);
        ctx.wr32(esp, 0x50);
        copy_guid(ctx, OWN_SESSION_GUID, esp + 8);
        copy_guid(ctx, APPLICATION_GUID, esp + 0x18);
        ctx.wr32(esp + 0xe8, 0xd4);
        let object = super::object(ctx);
        ctx.push_residue(&[object, esp, esp + 0xe8]);
        let (r, size, desc) = ctx.host().dplay.get_session_desc(object, esp, 0xd4);
        ctx.host_wr_bytes(esp + 0xe8, &size.to_le_bytes());
        ctx.host_wr_bytes(esp, &desc);
        if r != 0 {
            return r;
        }
        let players = ctx.rd32(esp + 0x2c);
        REMOTE_COUNT.set(ctx, players);
        copy_guid(ctx, esp + 8, OWN_SESSION_GUID);
        SESSION_PLAYERS.set(ctx, 0);
        let r = super::dplay_calls::enum_players(ctx, OWN_SESSION_GUID, REMOTE_PLAYER_CALLBACK, 0, 0);
        if r != 0 {
            return r;
        }
        LOCAL_CREATED.set(ctx, 1);
        0
    })
}

/// Guest `0x46cdd2`: leaves the session: destroys the local player (`DestroyPlayer`, vtable +0x24)
/// when [`LOCAL_CREATED`] is set and closes the session (`Close`, +0x10) when [`SESSION_OPEN`]
/// is set, each clearing its flag; the error code of a failing call is answered at once. Then the
/// session block, the own instance id, the local player id and the first four handles are
/// cleared and 0 is answered.
#[port(0x46cdd2, frame = 0xc, abi = "-> eax", check = 0x8ec5_cc8f, clobbers = "eflags")]
pub fn leave(ctx: &mut Ctx) -> u32 {
    if LOCAL_CREATED.get(ctx) != 0 {
        let (object, local) = (super::object(ctx), LOCAL_PLAYER_ID.get(ctx));
        ctx.push_residue(&[object, local]);
        let r = ctx.host().dplay.destroy_player(object, local);
        if r != 0 {
            return r;
        }
        LOCAL_CREATED.set(ctx, 0);
    }
    if SESSION_OPEN.get(ctx) != 0 {
        let object = super::object(ctx);
        ctx.push_residue(&[object]);
        let r = ctx.host().dplay.close(object);
        if r != 0 {
            return r;
        }
        SESSION_OPEN.set(ctx, 0);
    }
    memset(ctx, SESSION_BLOCK, 0, 0x1a8);
    memset(ctx, OWN_SESSION_GUID, 0, 0x10);
    memset(ctx, LOCAL_PLAYER_ID.addr, 0, 4);
    memset(ctx, REMOTE_HANDLES.addr, 0, 0x10);
    0
}

/// Guest `0x46ce60`: leaves the session ([`leave`]), then, when entry 4 of [`REMOTE_HANDLES`] is
/// set (the DirectPlay object exists), releases the object (`Release`, vtable +8) and clears the
/// object pointer and that entry.
#[port(0x46ce60, frame = 0xc, abi = "", check = 0xd3d8_e41a, clobbers = "eax, eflags")]
pub fn release(ctx: &mut Ctx) {
    leave(ctx);
    if REMOTE_HANDLES.get(ctx, 4) != 0 {
        let object = super::object(ctx);
        ctx.push_residue(&[object]);
        ctx.host().dplay.release(object);
        DPLAY_OBJECT.set(ctx, 0);
        REMOTE_HANDLES.set(ctx, 4, 0);
    }
}

/// `Receive` errors answered as [`RECV_UNKNOWN`]; the last is "no messages".
const KNOWN_ERRORS: [u32; 5] = [0x8000_4005, 0x8007_0057, 0x8877_0082, 0x8877_0096, 0x8877_00be];

/// System message types of the first dword of a received message.
const DPSYS_CREATE_PLAYER: u32 = 3;
const DPSYS_DELETE_PLAYER: u32 = 5;
const DPSYS_SESSION_LOST: u32 = 0x31;
const DPSYS_HOST: u32 = 0x101;

/// Copies `n` bytes from `from` to `to` upwards, one byte at a time (the regions may overlap
/// with `to` below `from`).
fn copy_up(ctx: &mut Ctx, from: u32, to: u32, n: u32) {
    for i in 0..n {
        let b = ctx.rd8(from.wrapping_add(i));
        ctx.wr8(to.wrapping_add(i), b);
    }
}

/// The part of [`receive`] for a player that left: the last of the `count` remote players with `handle` is taken off
/// the tables, the later ones moving down.
pub(super) fn remove_remote(ctx: &mut Ctx, handle: u32, count: u32) {
    let mut found: i32 = -1;
    for i in 0..count as i32 {
        if REMOTE_HANDLES.get(ctx, i as u32) == handle {
            found = i;
        }
    }
    if found != -1 {
        let (idx, n) = (found as u32, count);
        if found < (count as i32).wrapping_sub(1) {
            let names = REMOTE_NAMES;
            let bytes = n.wrapping_sub(idx).wrapping_mul(0x40).wrapping_sub(0x40);
            copy_up(ctx, names + idx * 0x40 + 0x40, names + idx * 0x40, bytes);
            let words = n.wrapping_sub(idx).wrapping_mul(4).wrapping_sub(4);
            for table in [REMOTE_IDS.addr, REMOTE_HANDLES.addr] {
                copy_up(ctx, table + idx * 4 + 4, table + idx * 4, words);
            }
        }
        REMOTE_COUNT.set(ctx, count.wrapping_sub(1));
    }
}

/// Guest `0x46ce8c`: receives one message into `data` (its size is the dword at `size_ptr`;
/// `Receive`, vtable +0x64, no flags) and says what happened. A failing `Receive` answers
/// [`RECV_NO_DATA`] for a buffer too small (its size then being what the
/// message needs), [`RECV_UNKNOWN`] for the codes in [`KNOWN_ERRORS`] and
/// otherwise `default` (the caller's EDI, passed through). A message from a player (sender
/// id not 0) stores the id of the remote player with that handle (0 if unknown) at `out_id` and
/// answers 0, or 1 when that id is 0. A system message (sender 0) is by its type: 3, a player
/// joined (id, handle and name stored from the message, the index kept, answers [`RECV_JOINED`]);
/// 5, a player left (the last remote player with that handle is removed, the later ones moving
/// down; answers [`RECV_LEFT`]); 0x31, [`RECV_LOST`]; 0x101, [`HOSTING`] set and
/// [`RECV_NEW_HOST`]; any other, [`RECV_UNKNOWN`].
#[port(
    0x46ce8c,
    abi = "eax=data:u32, edx=size_ptr:u32, ebx=out_id:u32, edi=default:u32 -> eax",
    check = 0xdb9f_396a,
    clobbers = "edx, ebx, eflags"
)]
pub fn receive(ctx: &mut Ctx, data: u32, size_ptr: u32, out_id: u32, default: u32) -> u32 {
    // The frame: 4 saved registers and two locals (sender and receiver ids).
    let r = ctx.with_stack(0x18, |ctx, esp| {
        let object = super::object(ctx);
        ctx.push_residue(&[object, esp, esp + 4, 0, data, size_ptr]);
        let size = ctx.host_bytes(size_ptr, 4);
        let size = u32::from_le_bytes([size[0], size[1], size[2], size[3]]);
        let got = ctx.host().dplay.receive(object, 0, data, size);
        if let Some(n) = got.size {
            ctx.host_wr_bytes(size_ptr, &n.to_le_bytes());
        }
        if let Some(m) = got.message {
            ctx.host_wr_bytes(data, &m.data);
            ctx.host_wr_bytes(esp, &m.from.to_le_bytes());
            ctx.host_wr_bytes(esp + 4, &m.to.to_le_bytes());
        }
        let r = got.result;
        // Written only by a call that worked.
        (r, if r == 0 { ctx.rd32(esp) } else { 0 })
    });
    let (r, from) = r;
    if r != 0 {
        return if r == rl_host::dplay::DPERR_BUFFERTOOSMALL {
            RECV_NO_DATA
        } else if KNOWN_ERRORS.contains(&r) {
            RECV_UNKNOWN
        } else {
            default
        };
    }
    let count = REMOTE_COUNT.get(ctx);
    if from != 0 {
        let mut found = 0;
        for i in 0..(count as i32).max(0) as u32 {
            if REMOTE_HANDLES.get(ctx, i) == from {
                found = REMOTE_IDS.get(ctx, i);
                break;
            }
        }
        ctx.wr32(out_id, found);
        return (found == 0) as u32;
    }
    match ctx.rd32(data) {
        DPSYS_CREATE_PLAYER => {
            let id = ctx.rd32(data + 8);
            REMOTE_IDS.set(ctx, count, id);
            REMOTE_HANDLES.set(ctx, count, id);
            let slot = REMOTE_NAMES.wrapping_add(count << 6);
            memset(ctx, slot, 0, 0x3f);
            let name = ctx.rd32(data + 0x20);
            let slot = REMOTE_NAMES.wrapping_add(REMOTE_COUNT.get(ctx) << 6);
            strncpy(ctx, slot, name, 0x3f);
            let at = REMOTE_COUNT.get(ctx);
            REMOTE_INDEXES.set(ctx, at, at);
            REMOTE_COUNT.set(ctx, REMOTE_COUNT.get(ctx).wrapping_add(1));
            RECV_JOINED
        }
        DPSYS_DELETE_PLAYER => {
            let handle = ctx.rd32(data + 8);
            remove_remote(ctx, handle, count);
            RECV_LEFT
        }
        DPSYS_SESSION_LOST => RECV_LOST,
        DPSYS_HOST => {
            HOSTING.set(ctx, 1);
            RECV_NEW_HOST
        }
        _ => RECV_UNKNOWN,
    }
}

/// Guest `0x46d430`, `EnumPlayers` callback of [`create_local_player`] (five stack words, the
/// callee removes them): stores the player id `dpid` as the handle and id of the next slot (from
/// [`SESSION_PLAYERS`]) and its name (the short name at +8 of `name`, at most 0x3f bytes in a
/// cleared slot of 0x40), then counts the slot in [`SESSION_PLAYERS`] and [`REMOTE_COUNT`].
/// Answers 1 (go on) while fewer than 4 players are counted.
#[port(
    0x46d430,
    abi = "stack0=dpid:u32, stack2=name:u32 -> eax",
    pop = 20,
    check = 0x51e5_c59c,
    clobbers = "edx, eflags"
)]
pub fn player_callback(ctx: &mut Ctx, dpid: u32, name: u32) -> u32 {
    let at = SESSION_PLAYERS.get(ctx);
    memset(ctx, REMOTE_NAMES.wrapping_add(at << 6), 0, 0x40);
    let at = SESSION_PLAYERS.get(ctx);
    REMOTE_HANDLES.set(ctx, at, dpid);
    REMOTE_IDS.set(ctx, at, dpid);
    let short = ctx.rd32(name.wrapping_add(8));
    strncpy(ctx, REMOTE_NAMES.wrapping_add(at << 6), short, 0x3f);
    let n = SESSION_PLAYERS.get(ctx).wrapping_add(1);
    SESSION_PLAYERS.set(ctx, n);
    REMOTE_COUNT.set(ctx, n);
    ((n as i32) < 4) as u32
}

/// Guest `0x46d49c`, `EnumPlayers` callback of [`crate::multiplayer::enum_sessions`] (five stack
/// words, removed by the callee): copies the short name of the player (at +8 of `name`, at most
/// 0x3f bytes) into the cleared slot of 0x40 bytes `SESSION_PLAYERS` along from `context`, and
/// counts it. Answers 1 while fewer than 4 players are counted.
#[port(
    0x46d49c,
    abi = "stack2=name:u32, stack4=context:u32 -> eax",
    pop = 20,
    check = 0x0e90_13d9,
    clobbers = "edx, ecx, eflags"
)]
pub fn session_player_callback(ctx: &mut Ctx, name: u32, context: u32) -> u32 {
    let slot = (SESSION_PLAYERS.get(ctx) << 6).wrapping_add(context);
    memset(ctx, slot, 0, 0x40);
    let short = ctx.rd32(name.wrapping_add(8));
    strncpy(ctx, slot, short, 0x3f);
    let n = SESSION_PLAYERS.get(ctx).wrapping_add(1);
    SESSION_PLAYERS.set(ctx, n);
    ((n as i32) < 4) as u32
}

/// Guest `0x46d4df`, `EnumSessions` callback of [`crate::multiplayer::enum_sessions`] (four
/// stack words, removed by the callee): unless `flags` has bit 0 (timed out), stores the
/// session's instance id (at +8 of `desc`) in [`SESSION_GUIDS`], and in the record of 0x1a8 bytes
/// [`SESSION_COUNT`] along from `context` its player count (+0x2c of `desc`, at +0x80) and its
/// name (the dword at +0x30, at most 0x7f bytes), then counts it. Answers 1 while no more than 4
/// sessions are counted, else 0 (also for a timed out call).
#[port(
    0x46d4df,
    abi = "stack0=desc:u32, stack2=flags:u32, stack3=context:u32 -> eax",
    pop = 16,
    check = 0xd0ee_f20b,
    clobbers = "edx, ecx, eflags"
)]
pub fn session_callback(ctx: &mut Ctx, desc: u32, flags: u32, context: u32) -> u32 {
    let count = SESSION_COUNT.get(ctx);
    let record = count.wrapping_mul(SESSION_RECORD).wrapping_add(context);
    if flags as u8 & 1 != 0 {
        return 0;
    }
    copy_guid(ctx, desc.wrapping_add(8), SESSION_GUIDS.wrapping_add(count << 4));
    memset(ctx, record, 0, 0x80);
    let players = ctx.rd32(desc.wrapping_add(0x2c));
    ctx.wr32(record.wrapping_add(0x80), players);
    let name = ctx.rd32(desc.wrapping_add(0x30));
    strncpy(ctx, record, name, 0x7f);
    let n = SESSION_COUNT.get(ctx).wrapping_add(1);
    SESSION_COUNT.set(ctx, n);
    ((n as i32) <= 4) as u32
}

/// Guest `0x46d55c`, a five word callback (removed by the callee) whose first argument is the
/// instance id of a session and the second its name: stores the id in [`ENUM_GUIDS`] and the
/// name in the record of 0x80 bytes [`ENUM_COUNT`] along from `context`, then counts it. Answers
/// 1 while fewer than 6 are counted. The name is first copied whole (without a limit), then
/// the record is cleared and the name copied again, at most 0x7f bytes, unless the stub
/// [`no_error`](crate::multiplayer::no_error) (always 0) were to answer an error.
#[port(
    0x46d55c,
    frame = 0x10,
    abi = "stack0=guid:u32, stack1=name:u32, stack4=context:u32 -> eax",
    pop = 20,
    check = 0xd0ee_f20b,
    clobbers = "edx, ecx, eflags"
)]
pub fn name_callback(ctx: &mut Ctx, guid: u32, name: u32, context: u32) -> u32 {
    let count = ENUM_COUNT.get(ctx);
    let record = (count << 7).wrapping_add(context);
    copy_guid(ctx, guid, ENUM_GUIDS.wrapping_add(count << 4));
    memset(ctx, record, 0, 0x80);
    let (mut from, mut to) = (name, record);
    loop {
        let c = ctx.rd8(from);
        ctx.wr8(to, c);
        from = from.wrapping_add(1);
        to = to.wrapping_add(1);
        if c == 0 {
            break;
        }
    }
    if crate::multiplayer::no_error(ctx) == 0 {
        memset(ctx, record, 0, 0x80);
        strncpy(ctx, record, name, 0x7f);
    }
    let n = ENUM_COUNT.get(ctx).wrapping_add(1);
    ENUM_COUNT.set(ctx, n);
    ((n as i32) < 6) as u32
}

/// Guest `0x46c9ac`: lists the DirectPlay service providers. [`ENUM_COUNT`] is cleared, then
/// `DirectPlayEnumerate` calls [`name_callback`] for each provider with `list` as its context
/// (a record of 0x80 bytes per name). Answers the DirectPlay result; on success (0) the count
/// is also stored at `count_out`.
#[port(
    0x46c9ac,
    frame = 0x14,
    abi = "eax=list:u32, edx=count_out:u32 -> eax",
    check = 0xa434_e144,
    clobbers = "edx, eflags"
)]
pub fn enum_providers(ctx: &mut Ctx, list: u32, count_out: u32) -> u32 {
    ENUM_COUNT.set(ctx, 0);
    let r = super::dplay_calls::enumerate(ctx, NAME_CALLBACK, list);
    if r != 0 {
        return r;
    }
    let n = ENUM_COUNT.get(ctx);
    ctx.wr32(count_out, n);
    0
}

/// Guest `0x46c9d3`: makes the DirectPlay object for provider number `index` of the list
/// [`enum_providers`] made: `DirectPlayCreate` with the provider's id, then `QueryInterface` for the
/// interface the game uses ([`INTERFACE_GUID`]), which becomes [`DPLAY_OBJECT`], and `Release` of
/// the first object. Then [`PROVIDER`] is `index`, entry 4 of [`REMOTE_HANDLES`] is 1 and 0 is
/// answered. [`NO_SESSION`] is answered when there is no such provider or an object already, and a
/// failing call's error (the first object is then not released).
#[port(0x46c9d3, abi = "eax=index:u32 -> eax", check = 0xf21e_d48a, clobbers = "eflags")]
pub fn create_object(ctx: &mut Ctx, index: u32) -> u32 {
    if (index as i32) < 0 || index as i32 >= ENUM_COUNT.get(ctx) as i32 || DPLAY_OBJECT.get(ctx) != 0 {
        return NO_SESSION;
    }
    // The frame: 5 saved registers and the first object.
    ctx.with_stack(0x18, |ctx, esp| {
        ctx.wr32(esp, 0);
        ctx.push_residue(&[ENUM_GUIDS.wrapping_add(index << 4), esp, 0]);
        let mut host = ctx.host();
        let heap = &mut *host.heap;
        let (r, object) = host.dplay.create(heap);
        drop(host);
        if r != 0 {
            return r;
        }
        ctx.host_wr_bytes(esp, &object.to_le_bytes());
        let object = ctx.rd32(esp);
        ctx.push_residue(&[object, INTERFACE_GUID, DPLAY_OBJECT.addr]);
        let mut host = ctx.host();
        let heap = &mut *host.heap;
        let (r, made) = host.dplay.query_interface(heap, object);
        drop(host);
        if r != 0 {
            return r;
        }
        ctx.host_wr_bytes(DPLAY_OBJECT.addr, &made.to_le_bytes());
        ctx.push_residue(&[object]);
        ctx.host().dplay.release(object);
        PROVIDER.set(ctx, index);
        REMOTE_HANDLES.set(ctx, 4, 1);
        0
    })
}
