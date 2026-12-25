//! Player (clan) records ([`crate::layout::players::Player`]) and what clans hold against each other. `docs/re/AI.md`.
//! Owned by [`Players`] and [`Local`] (P6-36, `docs/BRIDGE.md`).

use crate::bridge::{Part, Reader, Writer};
use crate::layout::TICK_COUNTER;
use crate::layout::players::*;
use crate::layout::units::LIST_OWNER;
use crate::port::{Ctx, Mem, port};
use rl_mem::Table;
use std::array::from_fn;

/// The fields in the digest's list ([`crate::digest::table`]).
const RECORDS: &str = "players.records";
const SAVED: &str = "players.saved records";
const ACTS: &str = "players.hostile acts";
const FLAGS: &str = "players.pair flags";
const THEFTS: &str = "players.thefts left";
const GRUDGES: &str = "players.grudge events";
const LOCAL: &str = "players.new game, local clan";

/// The clans and what they hold against each other.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Players {
    /// [`PLAYER_COUNT`] of them; none before the game has allocated them.
    pub records: Vec<PlayerRecord>,
    /// The copy that a mission leaves for the next ([`save_diplomacy`]): as many.
    pub saved: Vec<PlayerRecord>,
    /// [`hostile_acts`].
    pub hostile_acts: [HostileActsRecord; HostileActs::COUNT as usize],
    /// [`pair_flag_of`].
    pub pair_flags: [PairFlagRecord; PairFlag::COUNT as usize],
    pub thefts: [TheftsRecord; Thefts::COUNT as usize],
    pub grudges: [GrudgeRecord; GrudgeEvent::COUNT as usize],
    /// [`free_players`] has freed the two blocks, and their pointers still hold the addresses: a block found
    /// there is somebody else's.
    freed: bool,
}

impl Default for Players {
    fn default() -> Players {
        Players {
            records: Vec::new(),
            saved: Vec::new(),
            hostile_acts: from_fn(|_| HostileActsRecord::from_bytes(&[0; 4])),
            pair_flags: from_fn(|_| PairFlagRecord::from_bytes(&[0; 4])),
            thefts: from_fn(|_| TheftsRecord::from_bytes(&[0])),
            grudges: from_fn(|_| GrudgeRecord::from_bytes(&[0; 16])),
            freed: false,
        }
    }
}

impl Part for Players {
    fn fields(&self) -> &'static [&'static str] {
        let all = &[ACTS, FLAGS, THEFTS, GRUDGES, RECORDS, SAVED];
        if self.freed { &all[..4] } else { all }
    }

    fn size(&self, field: &str) -> u32 {
        match field {
            RECORDS => self.records.len() as u32 * Player::STRIDE,
            SAVED => self.saved.len() as u32 * Player::STRIDE,
            ACTS => HostileActs::COUNT * HostileActs::STRIDE,
            FLAGS => PairFlag::COUNT * PairFlag::STRIDE,
            THEFTS => Thefts::COUNT * Thefts::STRIDE,
            _ => GrudgeEvent::COUNT * GrudgeEvent::STRIDE,
        }
    }

    fn read(&mut self, field: &str, r: &mut Reader) {
        let records = |r: &mut Reader| {
            (0..r.len() / Player::STRIDE).map(|i| PlayerRecord::from_bytes(&r.bytes(i * Player::STRIDE))).collect()
        };
        match field {
            RECORDS => self.records = records(r),
            SAVED => self.saved = records(r),
            ACTS => self.hostile_acts = from_fn(|i| HostileActsRecord::from_bytes(&r.bytes(i as u32 * 4))),
            FLAGS => self.pair_flags = from_fn(|i| PairFlagRecord::from_bytes(&r.bytes(i as u32 * 4))),
            THEFTS => self.thefts = from_fn(|i| TheftsRecord::from_bytes(&r.bytes(i as u32))),
            _ => self.grudges = from_fn(|i| GrudgeRecord::from_bytes(&r.bytes(i as u32 * GrudgeEvent::STRIDE))),
        }
    }

    fn write(&self, field: &str, w: &mut Writer) {
        let records = |w: &mut Writer, all: &[PlayerRecord]| {
            (0..).zip(all).for_each(|(i, p)| w.bytes(i * Player::STRIDE, &p.to_bytes()));
        };
        match field {
            RECORDS => records(w, &self.records),
            SAVED => records(w, &self.saved),
            ACTS => (0..).zip(&self.hostile_acts).for_each(|(i, a)| w.bytes(i * 4, &a.to_bytes())),
            FLAGS => (0..).zip(&self.pair_flags).for_each(|(i, f)| w.bytes(i * 4, &f.to_bytes())),
            THEFTS => (0..).zip(&self.thefts).for_each(|(i, t)| w.bytes(i, &t.to_bytes())),
            _ => (0..).zip(&self.grudges).for_each(|(i, e)| w.bytes(i * GrudgeEvent::STRIDE, &e.to_bytes())),
        }
    }
}

/// What is this computer's own. A part of its own: most ports look at the clan played here, few at the players.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Local {
    pub clan: LocalClanRecord,
}

impl Default for Local {
    fn default() -> Local {
        Local { clan: LocalClanRecord::from_bytes(&[0; 4]) }
    }
}

impl Part for Local {
    fn fields(&self) -> &'static [&'static str] {
        &[LOCAL]
    }

    fn size(&self, _: &str) -> u32 {
        LocalClan::STRIDE
    }

    fn read(&mut self, _: &str, r: &mut Reader) {
        self.clan = LocalClanRecord::from_bytes(&r.bytes(0));
    }

    fn write(&self, _: &str, w: &mut Writer) {
        w.bytes(0, &self.clan.to_bytes());
    }
}

/// The records of a table of [`Players`], for the accessors of its handle.
macro_rules! table {
    ($record:ty, $field:ident) => {
        impl Table<$record> for Ctx<'_> {
            fn record(&self, index: u32) -> &$record {
                &self.state().players.$field[index as usize]
            }

            fn record_mut(&mut self, index: u32) -> &mut $record {
                &mut self.state_mut().players.$field[index as usize]
            }
        }
    };
}
table!(PlayerRecord, records);
table!(HostileActsRecord, hostile_acts);
table!(PairFlagRecord, pair_flags);
table!(TheftsRecord, thefts);
table!(GrudgeRecord, grudges);

impl Table<LocalClanRecord> for Ctx<'_> {
    fn record(&self, _: u32) -> &LocalClanRecord {
        &self.state().local.clan
    }

    fn record_mut(&mut self, _: u32) -> &mut LocalClanRecord {
        &mut self.state_mut().local.clan
    }
}

/// The record of `clan` where the original keeps it, for host code that works on the original's memory (within
/// `with_memory`: the console, the network).
pub fn in_memory<M: Mem + ?Sized>(m: &M, clan: u32) -> PlayerRecord {
    let mut b = [0; Player::STRIDE as usize];
    m.rd_bytes(PLAYERS_PTR.get(m).wrapping_add(clan.wrapping_mul(Player::STRIDE)), &mut b);
    PlayerRecord::from_bytes(&b)
}

/// Changes the record that [`in_memory`] reads.
pub fn change_in_memory<M: Mem + ?Sized>(m: &mut M, clan: u32, change: impl FnOnce(&mut PlayerRecord)) {
    let mut p = in_memory(m, clan);
    change(&mut p);
    m.wr_bytes(PLAYERS_PTR.get(m).wrapping_add(clan.wrapping_mul(Player::STRIDE)), &p.to_bytes());
}

/// Works on the byte `off` from the start of the player records in guest memory, for a clan that has no
/// record: the original does not check, and what lies there may be anybody's.
pub(crate) fn beyond<R>(ctx: &mut Ctx, off: u32, f: impl FnOnce(&mut Ctx, u32) -> R) -> R {
    ctx.with_memory(|ctx| {
        let at = PLAYERS_PTR.get(ctx).wrapping_add(off);
        f(ctx, at)
    })
}

/// Guest `0x46d817`, with the register it returns: the controller of clan `al` (byte +1 of its
/// record), or [`CONTROLLER_AI`] in AL for clans 4 and up, the other bits of EAX kept. Rust
/// callers use [`controller`].
#[port(0x46d817, abi = "eax -> eax", check = 0xd5f1_dcc3, clobbers = "eflags")]
pub fn controller_reg(ctx: &mut Ctx, eax: u32) -> u32 {
    let clan = eax as u8;
    if clan < 4 { player(clan as u32).controller(ctx) as u32 } else { (eax & !0xff) | CONTROLLER_AI as u32 }
}

/// The controller of `clan`: none, human or AI ([`crate::layout::players::CONTROLLER_HUMAN`],
/// ...). Clans 4 and up (the black clan) count as AI.
pub fn controller(ctx: &mut Ctx, clan: u8) -> u8 {
    controller_reg(ctx, clan as u32) as u8
}

/// Guest `0x46d7f2`: sets up the record of clan `clan`: its clan number and its controller. A player who leaves a
/// network game while no human clan is free is clan 0xff (`0x45ea7c`): bytes in the heap past the records, in
/// the map picture's buffer.
#[port(0x46d7f2, abi = "eax=clan:u8, edx=controller:u8", check = 0xc3d6_5429, clobbers = "eax, eflags")]
pub fn init_record(ctx: &mut Ctx, clan: u8, controller: u8) {
    if clan as u32 >= PLAYER_COUNT {
        return beyond(ctx, clan as u32 * Player::STRIDE, |ctx, at| ctx.wr_bytes(at, &[clan, controller]));
    }
    player(clan as u32).set_clan(ctx, clan);
    player(clan as u32).set_controller(ctx, controller);
}

/// Guest `0x46d6d6`: stores the multiplayer player id of clan `clan`.
#[port(0x46d6d6, abi = "eax=clan:u8, edx=net_id:u32", check = 0x0639_6412, clobbers = "eax, edx, eflags")]
pub fn set_net_id(ctx: &mut Ctx, clan: u8, net_id: u32) {
    if clan as u32 >= PLAYER_COUNT {
        return beyond(ctx, clan as u32 * Player::STRIDE + 8, |ctx, at| ctx.wr32(at, net_id));
    }
    player(clan as u32).set_net_id(ctx, net_id);
}

/// Guest `0x46d600`: counts one more hostile act of clan `a` against clan `b`; nothing for clans
/// 4 and up.
#[port(0x46d600, abi = "eax=a:u8, edx=b:u8", check = 0x9107_3f99, clobbers = "eax, edx, eflags")]
pub fn count_hostile_act(ctx: &mut Ctx, a: u8, b: u8) {
    if a < 4 && b < 4 {
        let acts = hostile_acts(a as u32, b as u32);
        acts.set_count(ctx, acts.count(ctx).wrapping_add(1));
    }
}

/// Guest `0x46d628`: does nothing (a stub the game loop calls).
#[port(0x46d628, abi = "", check = 0xf924_200a)]
pub fn stub(_ctx: &mut Ctx) {}

/// Guest `0x46d629`: every 2000 ticks, for each ordered pair of different clans 0-3 that did no
/// hostile act since the last time, fires grudge event [`GRUDGE_QUIET`] (clan `a` against `b`);
/// every counter is reset to 0 on the way.
#[port(0x46d629, frame = 0x14, abi = "", check = 0xd565_414c, clobbers = "eax, eflags")]
pub fn quiet_grudges(ctx: &mut Ctx) {
    if !TICK_COUNTER.get(ctx).is_multiple_of(2000) {
        return;
    }
    for a in 0..4u32 {
        for b in 0..4u32 {
            if hostile_acts(a, b).count(ctx) == 0 && a != b {
                crate::diplomacy::grudge(ctx, a, b, GRUDGE_QUIET);
            }
            hostile_acts(a, b).set_count(ctx, 0);
        }
    }
}

/// Guest `0x46da1e`: whether the dword at row `a`, column `b` of the [`PairFlag`]s is not 0 (the
/// result is 0 or 1 in all of EAX).
#[port(0x46da1e, abi = "eax=a:u8, edx=b:u8 -> eax", check = 0xcec5_7a9f, clobbers = "eflags")]
pub fn pair_flag(ctx: &mut Ctx, a: u8, b: u8) -> u32 {
    (pair_flag_of(a as u32, b as u32).ticks(ctx) != 0) as u32
}

/// Guest `0x46da3b`: counts down each non-zero [`PairFlag`] (row `a`, column `b`); one
/// that reaches 0 in the row of the list owner lays out the overlay slots and raises the grudge
/// of `b` against `a` (event 9, [`crate::diplomacy::grudge`]).
#[port(0x46da3b, abi = "", check = 0x4ab0_a2b6, clobbers = "eax, eflags")]
pub fn pair_flags_tick(ctx: &mut Ctx) {
    for a in 0..4u32 {
        for b in 0..4u32 {
            let flag = pair_flag_of(a, b);
            let v = flag.ticks(ctx);
            if v == 0 {
                continue;
            }
            let v = v.wrapping_sub(1);
            flag.set_ticks(ctx, v);
            if v == 0 && a as u8 == LIST_OWNER.get(ctx) {
                crate::misc::slots::layout_slots(ctx, 1);
                crate::diplomacy::grudge(ctx, b, a, 9);
            }
        }
    }
}

/// Copies the alliance mask and the four attitudes of every clan 0-3 from the records `from` to `to`.
fn copy_diplomacy(from: &[PlayerRecord], to: &mut [PlayerRecord]) {
    for (from, to) in from.iter().zip(to).take(4) {
        to.ally_mask = from.ally_mask;
        to.attitude = from.attitude;
    }
}

/// Guest `0x46dee5`: saves the alliance masks and attitudes of the four clans from the player
/// records ([`PLAYERS_PTR`]) into the saved copy ([`SAVED_PLAYERS_PTR`]).
#[port(0x46dee5, abi = "", check = 0x29a8_1760, clobbers = "eax, eflags")]
pub fn save_diplomacy(ctx: &mut Ctx) {
    let p = &mut *ctx.state_mut().players;
    copy_diplomacy(&p.records, &mut p.saved);
}

/// Guest `0x46df41`: the reverse of [`save_diplomacy`]: restores the alliance masks and attitudes
/// from the saved copy, so both carry over to the next mission.
#[port(0x46df41, abi = "", check = 0x29a8_1760, clobbers = "eax, eflags")]
pub fn restore_diplomacy(ctx: &mut Ctx) {
    let p = &mut *ctx.state_mut().players;
    copy_diplomacy(&p.saved, &mut p.records);
}

/// Guest `0x46d6c2`: frees the live player records ([`PLAYERS_PTR`]) and the saved copy
/// ([`SAVED_PLAYERS_PTR`]); a tail call frees the saved copy last.
#[port(0x46d6c2, abi = "", check = 0x8338_e6c2, clobbers = "eax, eflags")]
pub fn free_players(ctx: &mut Ctx) {
    // The records go back first: the next user of a block may find them there.
    ctx.with_memory(|ctx| {
        let live = PLAYERS_PTR.get(ctx);
        crate::memory::free_locked(ctx, live);
        let saved = SAVED_PLAYERS_PTR.get(ctx);
        crate::memory::free_locked(ctx, saved);
    });
    ctx.state_mut().players.own_mut().freed = true;
}

/// Guest `0x46dcb4`: sets up the four player records for a new game. Clan 0 is human, clans 1-3
/// are AI (the clan numbers are written too); every ally mask is cleared; the list owner is
/// clan 0 and the flag [`LocalClan::new_game`] is set. The saved copy's mask for each clan is its
/// own bit, and the pair flags and every attitude (live and saved) are cleared. (The original
/// also has an unreachable branch that would tell the list owner about alliances.)
#[port(0x46dcb4, abi = "", check = 0xd2e5_2d7f, clobbers = "eax, eflags")]
pub fn init_new_game(ctx: &mut Ctx) {
    LocalClan::at(0).set_new_game(ctx, 1);
    LIST_OWNER.set(ctx, 0);
    for (clan, controller) in [(0u32, CONTROLLER_HUMAN), (1, CONTROLLER_AI), (2, CONTROLLER_AI), (3, CONTROLLER_AI)] {
        let p = player(clan);
        p.set_clan(ctx, clan as u8);
        p.set_controller(ctx, controller);
    }
    for clan in 0..4u32 {
        player(clan).set_ally_mask(ctx, 0);
    }
    for clan in 0..4u32 {
        ctx.state_mut().players.saved[clan as usize].ally_mask = 1u8 << clan;
    }
    for row in 0..4u32 {
        for col in 0..4u32 {
            pair_flag_of(row, col).set_ticks(ctx, 0);
            player(row).set_attitude(ctx, col, 0);
            ctx.state_mut().players.saved[row as usize].attitude[col as usize] = 0;
        }
    }
}

/// Bytes of the player records and of their saved copy in a save file (5 records of 0x14, the
/// fifth never written to by the game), and of one row of [`PairFlag`]s.
const RECORDS_BYTES: u32 = 0x64;
const PAIR_ROW_BYTES: u32 = 0x10;

/// Guest `0x46ddfc`: reads the player records, the four rows of [`PairFlag`]s and, for a save
/// of `version` 5 or later (signed), the saved copy. For an older save the saved copy is not in
/// the file: the live ally masks and attitudes are copied into it instead.
#[port(0x46ddfc, frame = 0x10, abi = "eax=version:u32", check = 0x9c4d_17b1, clobbers = "eax, eflags")]
pub fn load(ctx: &mut Ctx, version: u32) {
    let has_copy = version as i32 >= 5;
    ctx.with_memory(|ctx| {
        let live = PLAYERS_PTR.get(ctx);
        crate::savefile::read(ctx, live, RECORDS_BYTES);
        for row in 0..4u32 {
            crate::savefile::read(ctx, PairFlag::BASE + row * PAIR_ROW_BYTES, PAIR_ROW_BYTES);
        }
        if has_copy {
            let saved = SAVED_PLAYERS_PTR.get(ctx);
            crate::savefile::read(ctx, saved, RECORDS_BYTES);
        }
    });
    if !has_copy {
        save_diplomacy(ctx);
    }
}

/// Guest `0x46dea1`: writes what [`load`] reads: the player records, the four rows of
/// [`PairFlag`]s and the saved copy.
#[port(0x46dea1, frame = 0x8, abi = "", check = 0xe633_cda1, clobbers = "eax, eflags")]
pub fn save(ctx: &mut Ctx) {
    ctx.with_memory(|ctx| {
        let live = PLAYERS_PTR.get(ctx);
        crate::savefile::write(ctx, live, RECORDS_BYTES);
        for row in 0..4u32 {
            crate::savefile::write(ctx, PairFlag::BASE + row * PAIR_ROW_BYTES, PAIR_ROW_BYTES);
        }
        let saved = SAVED_PLAYERS_PTR.get(ctx);
        crate::savefile::write(ctx, saved, RECORDS_BYTES);
    });
}

#[cfg(test)]
mod tests;

/// Guest `0x46d6a3`: allocates the live player table and its saved copy (0x64 bytes each) into
/// [`PLAYERS_PTR`] and [`SAVED_PLAYERS_PTR`]. The counterpart of [`free_players`].
#[port(0x46d6a3, abi = "", check = 0x7290_7fbd, clobbers = "eax, eflags")]
pub fn alloc_players(ctx: &mut Ctx) {
    ctx.state_mut().players.own_mut().freed = false;
    ctx.with_memory(|ctx| {
        let live = crate::memory::alloc_locked(ctx, 0x64);
        PLAYERS_PTR.set(ctx, live);
        let saved = crate::memory::alloc_locked(ctx, 0x64);
        SAVED_PLAYERS_PTR.set(ctx, saved);
    });
}
