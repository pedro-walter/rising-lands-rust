//! Player (clan) records, thefts and grudges. `docs/re/AI.md`, `docs/re/THIEF.md`. The records of the players, their
//! acts, questions, thefts and grudge events are owned by [`crate::players::Players`], the local clan by
//! [`crate::players::Local`] (P6-36, `docs/BRIDGE.md`); [`ClanState`], [`ClanEntry`] and [`ClanFlag`] are in guest memory.

use crate::port::Ctx;
use rl_mem::{Global, view};

/// Pointer to the block of the live player records ([`Player`]), [`PLAYER_COUNT`] of them. `docs/re/AI.md`.
pub const PLAYERS_PTR: Global<u32> = Global::new(0x5080a8);

/// Records in the block at [`PLAYERS_PTR`] and in the one at [`SAVED_PLAYERS_PTR`]: the clans 0-3 and the black clan.
pub const PLAYER_COUNT: u32 = 5;

/// [`Player::controller`] values.
pub const CONTROLLER_NONE: u8 = 0;
pub const CONTROLLER_HUMAN: u8 = 1;
pub const CONTROLLER_AI: u8 = 2;

view! {
    /// A player record, 0x14 bytes, in the table at [`PLAYERS_PTR`] ([`player`]). It is reset only
    /// when a new game starts. `docs/re/AI.md`.
    pub Player @ *PLAYERS_PTR.addr, owned PlayerRecord, stride 0x14, count PLAYER_COUNT {
        /// The clan number, set by `0x46d7f2`.
        clan: u8 @ 0x0,
        /// [`CONTROLLER_NONE`], [`CONTROLLER_HUMAN`] or [`CONTROLLER_AI`].
        controller: u8 @ 0x1,
        /// Bit `b` set: this clan counts clan `b` as an ally (one-sided). `0x46d838` reads the
        /// byte as the top byte of the dword at +3.
        ally_mask: u8 @ 0x6,
        /// The multiplayer (DirectPlay) player id of a human clan; `0x46d6d6` sets it.
        net_id: u32 @ 0x8,
        /// `attitude[b]`: how much this clan likes clan `b`.
        attitude: [i16; 4] @ 0xc,
    }
}

/// Player record of `clan`; past the [`PLAYER_COUNT`] it is what the heap has there (unchecked).
pub const fn player(clan: u32) -> Player {
    Player::at(clan)
}

/// Pointer to the saved copy of the players' alliance masks and attitudes (`0x46dee5` saves into
/// it, `0x46df41` restores from it): a table of the same layout as [`PLAYERS_PTR`]'s
/// ([`crate::players::Players::saved`]).
pub const SAVED_PLAYERS_PTR: Global<u32> = Global::new(0x5080ac);

view! {
    /// What is this computer's own. Entry 7 of [`crate::layout::multiplayer::REMOTE_HANDLES`] has the same
    /// place; a session has at most 4 entries.
    pub LocalClan @ 0x508040, owned LocalClanRecord, stride 4, count 1 {
        /// Set to 1 by `0x46dcb4` (a new game). Role *unverified*.
        new_game: u8 @ 0x0,
        /// The clan the player here plays ([`LIST_OWNER`]).
        clan: u8 @ 0x1,
    }
}

/// [`LocalClan::clan`], as a variable.
#[derive(Clone, Copy, Debug)]
pub struct ListOwner;

/// The clan the player here plays, whose unit lists count for [`crate::units::ops::view_loudness`] (`0x440c5d`).
pub const LIST_OWNER: ListOwner = ListOwner;

impl ListOwner {
    pub fn get(self, ctx: &Ctx) -> u8 {
        LocalClan::at(0).clan(ctx)
    }

    pub fn set(self, ctx: &mut Ctx, clan: u8) {
        LocalClan::at(0).set_clan(ctx, clan);
    }
}

view! {
    /// The thefts a clan has left, by clan: 50 at map load; saved. `docs/re/THIEF.md`.
    pub Thefts @ 0x4e19bc, owned TheftsRecord, stride 1, count 4 {
        left: u8 @ 0x0,
    }
}

view! {
    /// Attitude events, 22 records of 16 bytes (`docs/re/AI.md`; widths from `0x475118`,
    /// `diplomacy::grudge`).
    pub GrudgeEvent @ 0x497288, owned GrudgeRecord, stride 16, count 22 {
        /// Added to the attitude, which is then clamped to -50..=50.
        delta: i32 @ 0x0,
        /// 1: the event changes every ordered pair of clans 0-3, not just the two involved.
        everyone: u8 @ 0x4,
        /// Firings since the event last applied.
        counter: u32 @ 0x8,
        /// The event applies on the firing that brings `counter` to this (unsigned) value.
        threshold: u32 @ 0xc,
    }
}

view! {
    /// Per-clan state, 16 bytes per clan (`clan_state` in `inventory/globals.csv`).
    /// `docs/re/AI.md`.
    pub ClanState @ 0x51a98c, stride 16, count 4 {
        /// Set once the clan's AI has started (`0x47f8f1`): the opening is over.
        started: u8 @ 0x0,
        /// Three switches of the AI's economy step (`0x485183`): 1 lets it ask for a task of kind 8;
        /// the build lists are followed while the second is set, the planner runs while the third is.
        b1: u8 @ 0x1,
        builds: u8 @ 0x2,
        plans: u8 @ 0x3,
        /// The running sum of the chances (in percent) of the four research areas, 0xff for an area
        /// that is finished (`0x47f36e`).
        research_weights: [u8; 4] @ 0x5,
        /// Non-zero once the clan is eliminated: grudges no longer involve it (`0x475118`).
        eliminated: u8 @ 0x4,
        /// AI ticks in a row with both [`crate::objectives::CLAN_COUNT_A`] and
        /// [`crate::objectives::CLAN_COUNT_B`] at 0; at 10 the clan is eliminated (`0x47f927`).
        idle_ticks: u8 @ 0x9,
    }
}

view! {
    /// An entry of the per-clan table at `0x4dfba0`: 26 entries of 0x12 bytes per clan
    /// ([`clan_entry`]). The roles of the fields are *unverified*.
    pub ClanEntry @ 0x4dfba0, stride 0x12 {
        w0: u16 @ 0x0,
        b2: u8 @ 0x2,
        w4: u16 @ 0x4,
        b6: u8 @ 0x6,
        w8: u16 @ 0x8,
        ba: u8 @ 0xa,
        bb: u8 @ 0xb,
        bc: u8 @ 0xc,
        bd: u8 @ 0xd,
        be: u8 @ 0xe,
        bf: u8 @ 0xf,
        b10: u8 @ 0x10,
        b11: u8 @ 0x11,
    }
}

/// Entries per clan in the [`ClanEntry`] table.
pub const CLAN_ENTRIES: u32 = 26;

/// Entry `idx` of `clan` (neither is checked, as in the original).
pub const fn clan_entry(clan: u32, idx: u32) -> ClanEntry {
    ClanEntry::at(clan.wrapping_mul(CLAN_ENTRIES).wrapping_add(idx))
}

/// Slots per clan in the [`ClanFlag`] table.
pub const CLAN_FLAGS: u32 = 22;

view! {
    /// A pair of bytes of the per-clan table at `0x4e02f0` (22 pairs per clan, [`clan_flag`]).
    /// Roles *unverified*.
    pub ClanFlag @ 0x4e02f0, stride 2 {
        a: u8 @ 0x0,
        b: u8 @ 0x1,
    }
}

/// Pair `idx` of `clan` (unchecked).
pub const fn clan_flag(clan: u32, idx: u32) -> ClanFlag {
    ClanFlag::at(clan.wrapping_mul(CLAN_FLAGS).wrapping_add(idx))
}

view! {
    /// The hostile acts of one clan against another since the last look ([`hostile_acts`]): `0x46d600`
    /// counts them, `0x46d629` turns a pair with none into a grudge.
    pub HostileActs @ 0x508044, owned HostileActsRecord, stride 4, count 25 {
        count: u32 @ 0x0,
    }
}

/// The hostile acts of clan `a` against clan `b`: rows of 5 (unchecked).
pub const fn hostile_acts(a: u32, b: u32) -> HostileActs {
    HostileActs::at(a.wrapping_mul(5).wrapping_add(b))
}

view! {
    /// The ticks that clan `b`'s question for an alliance still waits for clan `a`'s answer
    /// ([`pair_flag_of`]); 0: none. `0x46dadb` sets it, `0x46da3b` counts it down.
    pub PairFlag @ 0x5080b0, owned PairFlagRecord, stride 4, count 16 {
        ticks: u32 @ 0x0,
    }
}

/// The flag of row `a`, column `b` (4 rows of 4, unchecked).
pub const fn pair_flag_of(a: u32, b: u32) -> PairFlag {
    PairFlag::at(a.wrapping_mul(4).wrapping_add(b))
}

/// The grudge event that `0x46d629` fires for a pair with no hostile act in 2000 ticks.
pub const GRUDGE_QUIET: u32 = 0x13;
