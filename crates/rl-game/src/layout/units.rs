//! The unit table and unit stats. `docs/re/DEBUG.md`, `docs/re/THIEF.md`,
//! `docs/re/OBJECTIVES.md`.

use crate::bridge::Ref;
use crate::groups::List;
use crate::port::{ByAddress, Ctx};
use crate::sound::IndexPlace;
use crate::units::table::RECORDS;
use rl_mem::{Global, Mem, view};

/// Pointer to the unit records ([`Unit`]); slot 0 is unused. `docs/re/DEBUG.md`.
pub const UNITS_PTR: Global<u32> = Global::new(0x4e19a0);

/// The unit selected in the game view, or 0xffff for none (`0x443203` and the other unit
/// setters clear it when they touch that unit). Role inferred from those setters.
pub const SELECTED_UNIT: Global<u16> = Global::new(0x496304);
/// A byte cleared together with [`SELECTED_UNIT`] (role *unverified*).
pub const SELECTION_FLAG_A: Global<u8> = Global::new(0x4e0f36);
/// A second byte cleared together with [`SELECTED_UNIT`] (role *unverified*).
pub const SELECTION_FLAG_B: Global<u8> = Global::new(0x4e0f37);
/// Pointer to the selected unit's planned route (a `u16` count, then the tiles from the far end
/// back), written by `0x42f214`; cleared together with [`SELECTED_UNIT`].
pub const SELECTION_VALUE: Global<u32> = Global::new(0x4e0f3c);

pub use super::players::LIST_OWNER;

/// A unit slot whose group row the map view draws whoever owns it, or 0xffff for none (compared by
/// the unit draws of the map view). Role *unverified*.
pub const UNIT_ALWAYS_ROW: Global<u16> = Global::new(0x496ac2);
/// The byte at 0x508f8f (inside the dword at 0x508f8d): when nonzero the map view draws the group
/// row of every unit. Role *unverified*.
pub const SHOW_ALL_ROWS: Global<u8> = Global::new(0x508f8f);

/// A byte of the unit command state, nonzero lets `0x42eba4` and `0x42ece0` answer a command for
/// a unit that does not qualify otherwise (role *unverified*).
pub const COMMAND_FLAG: Global<u8> = Global::new(0x4e1771);

/// A 26 by 26 byte table indexed `[unit type a][unit type b]` (`0x44244d` sets entries to 1).
/// Role *unverified*.
pub const KIND_PAIR_FLAGS: u32 = 0x4e1934;

/// Pointer to an array of four pointers (one per clan) to arrays of 0x68-byte group records
/// indexed by unit type ([`crate::groups`]). Role inferred from `0x4474c7`.
pub const GROUP_TABLE: Global<u32> = Global::new(0x4e19b8);

/// Pointer to 0x320 dword pointers to blocks, one per unit slot, freed by `0x441ade`. Role
/// *unverified*.
pub const UNIT_BLOCKS_PTR: Global<u32> = Global::new(0x4e1924);

/// Unit types are 0-25.
pub const UNIT_TYPES: u32 = 26;

view! {
    /// A unit record, 0x114 bytes, owned by [`crate::units::table::Units`] (P6-76); the original's table is at [`UNITS_PTR`]. `docs/re/DEBUG.md`,
    /// `docs/re/THIEF.md`.
    pub Unit @ *UNITS_PTR.addr, owned UnitRecord, stride 0x114, count 800 {
        /// Owning clan.
        owner: u8 @ 0x0,
        /// Unit type, 0-25 (`unit_stats` index).
        kind: u8 @ 0x1,
        /// Action state (7 is idle; the thief case is 0x17, `docs/re/THIEF.md`).
        state: u8 @ 0x2,
        /// Slot count of the unit's member list, set by `units::clan_stats::set_list_slots`.
        list_slots: u16 @ 0xc,
        /// Tile, `y << 8 | x` (also at +0x7c and +0x7e).
        tile: u16 @ 0x8,
        /// The tile the unit is stepping onto; [`Unit::tile`] when it stands.
        next_tile: u16 @ 0x7c,
        /// The tile the unit is walking to; [`Unit::tile`] when it has nowhere to go.
        goal: u16 @ 0x7e,
        /// How the walk to [`Unit::goal`] goes on, a state of its own (`0x44930c`): 0 steps towards the
        /// goal, 3 asks for a route, 4 waits for it, 5 follows it, 6 waits before the next try.
        order_state: u8 @ 0x88,
        /// The counter of the current phase: up to 0x14 while blocked, or down to 0 at work.
        counter: u8 @ 0x8b,
        /// The current 32-place turret facing of types 0xc and 0xf; the type 0x11 follows its level
        /// ([`Unit::mode`]) with it.
        byte_94: u8 @ 0x94,
        /// Health, at most the type's [`UnitStats::max_health`] (the bar of the group panel, `0x410be4`).
        health: u16 @ 0x9a,
        /// The rank in the top three bits ([`crate::units::state`]), experience below. `0x4414f8` ranks the
        /// units of a clan by it.
        rank_value: u8 @ 0xaf,
        /// Range in tiles of the target search `0x453f74` (squared against the distance).
        range: u8 @ 0xbb,
        /// A byte `0x442139` compares with its argument (role *unverified*).
        filter_byte: u8 @ 0xbc,
        /// A mode byte (0x32 and 0 matter to `0x43eb64`). Role *unverified*.
        mode: u8 @ 0xab,
        /// The occupant words that the unit's own have replaced on its tiles, put back when it leaves
        /// (`0x43e138`): one, or four for a large type.
        saved_occupants: [u16; 4] @ 0xfa,
        /// What a thief is stealing from. Width *unverified*. `docs/re/THIEF.md`.
        steal_target: u16 @ 0xc0,
        /// What a thief steals. `docs/re/THIEF.md`.
        steal_kind: u16 @ 0xc4,
        /// The low byte of [`Unit::steal_kind`].
        steal_kind_low: u8 @ 0xc4,
        /// A flag set on the units in a unit list ([`UnitList`]) and cleared when one leaves
        /// (`0x472576`). Role *unverified*.
        list_flag: u8 @ 0xbd,
        /// The next unit of the same AI squad, 0xffff at the end ([`crate::ai::squads`]).
        squad_next: u16 @ 0x108,
        /// The AI squad the unit was added to ([`crate::ai::squads::add_unit`]).
        squad: u32 @ 0x10c,
        /// Rations: the hunger timer takes one each time it runs out (`0x452cc8`).
        rations: u16 @ 0x4,
        /// Set to 4 with a new unit, never read as far as known. Role *unverified*.
        byte_6: u8 @ 0x6,
        /// Entries in the unit's load, a group list ([`crate::groups`]) that starts here.
        load_len: u16 @ 0xa,
        /// Cleared with the load, never read ([`MemberList::word_4`]).
        load_word_4: u16 @ 0xe,
        /// The values of the load's entries.
        load_values: [u16; 30] @ 0x10,
        /// The kinds of the load's entries (2: a gathered piece).
        load_kinds: [u8; 36] @ 0x4c,
        /// The load's second counter, compared with [`Unit::list_slots`] for room.
        load_count: u16 @ 0x70,
        /// Set while the unit is on the map (0 inside a building or a carrier).
        on_map: u8 @ 0x72,
        /// The hunger timer (`0x452cc8`).
        hunger: u16 @ 0x74,
        /// What [`Unit::rations`] is set to after a meal.
        full_rations: u16 @ 0x76,
        /// Where the load goes: a tile or a building, by [`Unit::dest_mode`].
        dest: u16 @ 0x80,
        /// What [`Unit::dest`] is: 0 nothing, 1 a tile, 2 a building.
        dest_mode: u8 @ 0x82,
        /// The argument of the group action (state 0x11).
        action_arg: u16 @ 0x84,
        /// The low byte of [`Unit::action_arg`]: the marker kind unloaded.
        action_marker: u8 @ 0x84,
        /// The dwords that end at [`Unit::offset_x`] and [`Unit::offset_y`]: the unit step tests the
        /// offsets as their top bytes.
        dword_83: u32 @ 0x83,
        dword_84: u32 @ 0x84,
        /// Fraction of a tile walked, x and y.
        offset_x: u8 @ 0x86,
        offset_y: u8 @ 0x87,
        /// The phase of the current work, a second state byte.
        phase: u8 @ 0x89,
        /// The phase of an attack (`0x451914`): 0 approach, 1 strike, 2 wait, 3 done.
        attack_phase: u8 @ 0x8a,
        /// The facing to turn to and the current facing, 1-16.
        facing_want: u8 @ 0x90,
        facing: u8 @ 0x91,
        /// Ticks per turning step.
        turn_delay: u8 @ 0x93,
        /// Ticks since the last turning step.
        turn_ticks: u8 @ 0x92,
        /// How far the unit is on its way to the next tile (of 32), and what one tick adds.
        progress: u8 @ 0x97,
        speed: u8 @ 0x98,
        /// Set per type to 0, 2 or 3: how far the drawn unit shakes while it moves (0: not at all).
        shake: u8 @ 0x99,
        /// The order a walk (state 0x13) interrupted, a state number.
        order: u16 @ 0xa0,
        /// The tile that order was heading for.
        order_tile: u16 @ 0xa2,
        /// The animation frame, the frame count, the ticks per frame and the ticks so far.
        frame: u8 @ 0xa4,
        frames: u8 @ 0xa5,
        frame_delay: u8 @ 0xa7,
        frame_ticks: u8 @ 0xa9,
        /// Set while an agent (type 0x11) is in its raised mood (`0x4524ad`'s drift). Role *unverified*.
        byte_ae: u8 @ 0xae,
        /// The tile a gathering unit works on (0xffff none).
        work_tile: u16 @ 0xb2,
        /// What [`Unit::target`] is: 1 a unit, 3 a building, 5 a tile.
        target_mode: u8 @ 0xb7,
        /// The target of an attack, or the unit followed (0xffff none).
        target: u16 @ 0xb8,
        /// The type of the building a builder is to found (0xff none).
        site_kind: u8 @ 0xbe,
        /// The tiles queued after [`Unit::work_tile`] (a builder's wall, a type 0xe's round), and
        /// how many there are. They start at the byte of [`Unit::steal_kind`].
        waypoints: [u16; 10] @ 0xc4,
        waypoint_count: u16 @ 0xd8,
        /// Added to [`Unit::range`] for the fog the unit clears.
        sight_bonus: u8 @ 0xf5,
        /// Added to the type's fatigue time.
        hunger_bonus: u8 @ 0xf8,
        /// The building (or unit) of the current order; the same word as [`Unit::steal_target`].
        order_target: u16 @ 0xc0,
        /// The store a hungry unit walks to (0xffff: a tile), then the ticks since the death.
        word_c2: u16 @ 0xc2,
        /// The wanted 32-place turret facing; types 0xe and 0x10 look for targets only while it is set.
        byte_da: u8 @ 0xda,
        /// Frames of the death animation.
        death_frames: u8 @ 0xdb,
        /// Flag bits: 1 [`Unit::countdown_e4`] runs, 2 a timed unit, 3 [`Unit::countdown_ec`] runs.
        flags_dc: u8 @ 0xdc,
        countdown_e4: u32 @ 0xe4,
        countdown_ec: u32 @ 0xec,
        /// Their low words, which are what is tested for the end.
        countdown_e4_low: u16 @ 0xe4,
        countdown_ec_low: u16 @ 0xec,
        /// All four by INI section, 0 to 3 (`0x44ff7f` starts one): entry 1 is
        /// [`Unit::countdown_e4`], 3 is [`Unit::countdown_ec`].
        countdowns: [u32; 4] @ 0xe0,
        /// Set while the unit's sound is one of movement. Role inferred, *unverified*.
        sound_flag: u8 @ 0xf9,
        /// Ticks since the last shot, up to the reload time.
        reload_ticks: u16 @ 0x102,
        /// The unit's sound channel, 0xffffffff for none.
        sound: u32 @ 0x104,
        /// Set for the types that shoot: an effect of kind [`Unit::shot_kind`] flies to the target. The
        /// others strike the tile themselves.
        ranged: u8 @ 0x78,
        shot_kind: u8 @ 0x79,
        /// The frame of the attack animation at which the blow falls.
        fire_frame: u8 @ 0x7a,
        /// The two bytes `0x4524ad` moves the drawn facing of an agent (type 0x11) with. Role *unverified*.
        byte_95: u8 @ 0x95,
        byte_96: u8 @ 0x96,
        /// [`Unit::frames`] and [`Unit::frame_delay`] of the attack animation.
        attack_frames: u8 @ 0xa6,
        attack_frame_delay: u8 @ 0xa8,
        /// The squared distance the unit can attack over.
        reach_sq: u8 @ 0xb0,
        countdown_e8: u32 @ 0xe8,
        /// The rank marker of the unit is drawn while this is set. Role *unverified*.
        byte_ba: u8 @ 0xba,
        /// Cleared by `0x457b87`, never read as far as known. Roles *unverified*.
        word_8c: u16 @ 0x8c,
        byte_8e: u8 @ 0x8e,
        byte_9e: u8 @ 0x9e,
        byte_aa: u8 @ 0xaa,
        byte_b6: u8 @ 0xb6,
        /// Set to 0x63 by `0x457b87`. Role *unverified*.
        byte_9c: u8 @ 0x9c,
        /// Set per type by `0x457350`. Roles *unverified*.
        byte_9d: u8 @ 0x9d,
        byte_ac: u8 @ 0xac,
        byte_ad: u8 @ 0xad,
        /// The INI section ([`crate::layout::sections::IniSection`]) a type 4 unit casts in state 0x18.
        spell: u8 @ 0xf4,
        /// What the unit's rank takes off the damage it takes, and adds to the damage it does.
        armour_bonus: u8 @ 0xf6,
        damage_bonus: u8 @ 0xf7,
        /// The last [`Unit::state`] the AI reacted to (`0x483ed7`).
        seen_state: u8 @ 0x10a,
        /// The last [`Unit::phase`] the AI reacted to (`0x483ed7`).
        seen_phase: u8 @ 0x10b,
        /// The tick of the last attack order given to it (`0x473dbf`).
        attack_tick: u32 @ 0x110,
    }
}

/// Where the fields are in a record whose addresses the original passes on.
const LOAD_AT: u32 = 0xa;
const LIST_FLAG_AT: u32 = 0xbd;
const SAVED_OCCUPANTS_AT: u32 = 0xfa;
const SOUND_AT: u32 = 0x104;
const ATTACK_TICK_AT: u32 = 0x110;

impl Unit {
    /// Elements in [`Unit::saved_occupants`].
    pub const SAVED_OCCUPANTS_LEN: u32 = 4;

    /// The unit's load as a group list.
    pub const fn load(self) -> List {
        List::Unit(self)
    }

    /// Where the index of the unit's sound channel is.
    pub const fn index_place(self) -> IndexPlace {
        IndexPlace::Unit(self)
    }

    /// Where the original has the record: for what a register or the stack of the original holds, and for the
    /// host's file calls (within `Ctx::with_memory`). No port reads or writes a field by it.
    pub fn address<M: Mem + ?Sized>(self, m: &M) -> u32 {
        UNITS_PTR.get(m).wrapping_add(self.index.wrapping_mul(Self::STRIDE))
    }

    /// [`Unit::address`] of the load.
    pub fn load_address<M: Mem + ?Sized>(self, m: &M) -> u32 {
        self.address(m).wrapping_add(LOAD_AT)
    }

    /// [`Unit::address`] of [`Unit::sound`].
    pub fn sound_address<M: Mem + ?Sized>(self, m: &M) -> u32 {
        self.address(m).wrapping_add(SOUND_AT)
    }

    /// [`Unit::address`] of word `i` of [`Unit::saved_occupants`].
    pub fn saved_occupant_address<M: Mem + ?Sized>(self, m: &M, i: u32) -> u32 {
        self.address(m).wrapping_add(SAVED_OCCUPANTS_AT).wrapping_add(i.wrapping_mul(2))
    }

    /// Byte `at` of the record; one past its end is the next record's, as in the original. For the offsets that the
    /// game's data names (`0x483ed7`).
    pub fn byte(self, ctx: &Ctx, at: u32) -> u8 {
        if self.index < Self::COUNT && at < Self::STRIDE {
            return ctx.state().units.records[self.index as usize].byte(at as usize);
        }
        ByAddress(ctx).rd8(self.address(ctx).wrapping_add(at))
    }

    /// What a load sets in the record it has just read: the unit is on no list, has no attack order and no sound.
    /// Within `Ctx::with_memory`, where the record is still in memory `m`.
    pub fn reset_loaded_in_memory<M: Mem + ?Sized>(self, m: &mut M) {
        let at = self.address(m);
        self.clear_list_flag_in_memory(m);
        m.wr32(at.wrapping_add(ATTACK_TICK_AT), 0);
        m.wr32(at.wrapping_add(SOUND_AT), 0xffff_ffff);
    }

    /// Clears [`Unit::list_flag`] within `Ctx::with_memory`.
    pub fn clear_list_flag_in_memory<M: Mem + ?Sized>(self, m: &mut M) {
        let at = self.address(m);
        m.wr8(at.wrapping_add(LIST_FLAG_AT), 0);
    }

    /// The whole record, as the original keeps it.
    #[cfg(test)]
    pub(crate) fn bytes(self, ctx: &Ctx) -> [u8; Self::STRIDE as usize] {
        ctx.state().units.records[self.index as usize].to_bytes()
    }

    /// Sets what [`Unit::bytes`] gives.
    #[cfg(test)]
    pub(crate) fn set_bytes(self, ctx: &mut Ctx, b: &[u8; Self::STRIDE as usize]) {
        ctx.state_mut().units.records[self.index as usize] = UnitRecord::from_bytes(b);
    }

    /// Clears the whole record, for a test that starts anew.
    #[cfg(test)]
    pub(crate) fn wipe(self, ctx: &mut Ctx) {
        self.set_bytes(ctx, &[0; Self::STRIDE as usize]);
    }

    /// The unit whose load the original has at `addr`, if it is one of the table's.
    pub fn with_load_at(ctx: &Ctx, addr: u32) -> Option<Unit> {
        Self::with_field_at(ctx, addr, LOAD_AT, 1).map(|(u, _)| u)
    }

    /// The unit whose [`Unit::sound`] the original has at `addr`, if it is one of the table's.
    pub fn with_sound_at(ctx: &Ctx, addr: u32) -> Option<Unit> {
        Self::with_field_at(ctx, addr, SOUND_AT, 1).map(|(u, _)| u)
    }

    /// The unit and the index of the word of its [`Unit::saved_occupants`] that the original has at `addr`, if it is
    /// one of the table's.
    pub fn with_saved_occupant_at(ctx: &Ctx, addr: u32) -> Option<(Unit, u32)> {
        Self::with_field_at(ctx, addr, SAVED_OCCUPANTS_AT, Self::SAVED_OCCUPANTS_LEN)
    }

    /// The unit, and which of the `n` words from its byte `first` on, that the original has at `addr`. It costs a look
    /// for the table's block: only for an address that comes from a register or from the original's memory.
    fn with_field_at(ctx: &Ctx, addr: u32, first: u32, n: u32) -> Option<(Unit, u32)> {
        // Below the heap there is no unit.
        if addr < rl_mem::HEAP_BASE {
            return None;
        }
        let Ref::In(_, at) = ctx.find_field(addr, &[RECORDS]) else { return None };
        let off = (at % Self::STRIDE).checked_sub(first)?;
        (off.is_multiple_of(2) && off / 2 < n).then(|| (Unit::at(at / Self::STRIDE), off / 2))
    }
}

view! {
    /// A group list ([`crate::groups::List`]) in memory, 0x68 bytes: the records of [`GROUP_TABLE`]. A unit's load
    /// ([`Unit::load`]) has the same fields, with names in [`Unit`].
    pub MemberList, stride 0x68 {
        /// Entries in use.
        len: u16 @ 0x0,
        /// Entry slots to scan, and the room there is.
        slots: u16 @ 0x2,
        /// Cleared with the list. Role *unverified*.
        word_4: u16 @ 0x4,
        /// The entries: a unit slot, a marker kind, ..
        values: [u16; 30] @ 0x6,
        /// [`MemberList::values`] by single bytes.
        value_bytes: [u8; 60] @ 0x6,
        /// What each entry is: 1 a unit, 2 a gathered piece; 0 free.
        kinds: [u8; 30] @ 0x42,
        /// The room taken, compared with [`MemberList::slots`].
        count: u16 @ 0x66,
    }
}

view! {
    /// The unit lists at 0x508728, one per area, 0x200 bytes each: a count word, then slot
    /// words (unit slots). Layout inferred from `0x472576` and its callers; role *unverified*.
    pub UnitList @ 0x508728, stride 0x200, count 4 {
        /// Entries in use.
        len: u16 @ 0x0,
    }
}

/// Unit `slot` of the table. The context is not needed any more: it was, as long as the table was in memory.
pub fn unit<M: ?Sized>(_: &M, slot: u32) -> Unit {
    Unit::at(slot)
}

view! {
    /// Unit type stats from `RISING.INI`, 26 records of 0x32 bytes. `docs/re/DEBUG.md`,
    /// `docs/re/FORMATS.md`.
    pub UnitStats @ 0x4965ae, stride 0x32, count 26 {
        /// Recruit time (`TMPSRECRUTE`).
        recruit_time: u16 @ 0x0,
        /// Cost in potatoes (`COUTPATATE`).
        cost_potato: u16 @ 0x2,
        /// Cost in pieces (`COUTPIECE`).
        cost_piece: u16 @ 0x4,
        /// Cost in rock (`COUTROCHE`).
        cost_rock: u16 @ 0x6,
        /// The most [`Unit::health`] a unit of the type can have.
        max_health: u16 @ 0x8,
        /// `BLINDAGE` (armour); never read by the game (C01 in `docs/FIXES.md`).
        armour: u8 @ 0xb,
        /// `RAYON`.
        radius: u16 @ 0x2a,
        /// `PORTEE` squared.
        range_sq: u16 @ 0x2c,
        /// `FATIGUE`.
        fatigue: u16 @ 0x2e,
        /// `RECHARGE`.
        reload: u16 @ 0x30,
        /// The low bytes of the radius, the squared range and the reload time: what a new unit gets.
        radius_low: u8 @ 0x2a,
        range_sq_low: u8 @ 0x2c,
        reload_low: u8 @ 0x30,
    }
}

impl UnitStats {
    /// Offset of the type name in a [`UnitStats`] record (also the INI section, `NAME`, 30 bytes).
    pub fn name(self) -> u32 {
        self.addr + 0xc
    }
}

/// The channel of the sound that warns the player of an attack on his units (`0x450874`).
pub const ALARM_SOUND: Global<u32> = Global::new(0x496ac8);

/// `BONUSCAPITAINE` of the INI section `DIVERS` (read by `0x44188b`).
pub const CAPTAIN_BONUS: Global<u16> = Global::new(0x4965ac);

/// The damage of the attack kind 0x1d (the low byte of the word at `0x49716c`; the INI source is
/// *unverified*), read by `0x4502f0`.
pub const DAMAGE_WEAPON_1D: Global<u8> = Global::new(0x49716c);

/// The damage of the attack kind 0x1e (the low byte of the word at `0x49716e`; *unverified*).
pub const DAMAGE_WEAPON_1E: Global<u8> = Global::new(0x49716e);

/// Units alive that are not the human player's. `docs/re/OBJECTIVES.md`.
pub const OTHER_UNITS_ALIVE: Global<u16> = Global::new(0x4e1a38);

/// The human player's units alive: 0 is a defeat; 0xffff while loading. `docs/re/OBJECTIVES.md`.
pub const HUMAN_UNITS_ALIVE: Global<u16> = Global::new(0x4e1a3a);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::groups::List;
    use crate::map::regions::SavedOccupant;
    use crate::memory::alloc_locked;
    use crate::port::FromReg;
    use crate::port::testing::FlatBackend;
    use crate::sound::IndexPlace;

    /// What an address in a register is: the field of a unit that starts there, else just the address.
    #[test]
    fn an_address_in_a_register_tells_which_unit_s_field_it_is() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        let before = alloc_locked(&mut ctx, 0x400);
        let table = alloc_locked(&mut ctx, Unit::STRIDE * Unit::COUNT);
        UNITS_PTR.set(&mut ctx, table);
        for slot in [0, 7, 799] {
            let (u, at) = (unit(&ctx, slot), table + slot * 0x114);
            assert_eq!(List::from_call(&ctx, at + 0xa), List::Unit(u));
            assert_eq!(IndexPlace::from_call(&ctx, at + 0x104), IndexPlace::Unit(u));
            assert_eq!(SavedOccupant::from_call(&ctx, at + 0xfa), SavedOccupant::Unit(u, 0));
            let last = Unit::SAVED_OCCUPANTS_LEN - 1;
            assert_eq!(SavedOccupant::from_call(&ctx, at + 0xfa + last * 2), SavedOccupant::Unit(u, last));
        }
        // Another field, between two words, the blocks around the table, below the heap.
        let end = table + Unit::STRIDE * Unit::COUNT;
        for at in [table, table + 0xb, table + 0xc, table + 0xfb, before + 0xa, end + 0xa, end + 0x104, 0xa, 0x104] {
            assert!(matches!(List::from_call(&ctx, at), List::At(_)), "{at:#x}");
            assert_eq!(IndexPlace::from_call(&ctx, at), IndexPlace::At(at));
            assert_eq!(SavedOccupant::from_call(&ctx, at), SavedOccupant::At(at));
        }
    }
}
