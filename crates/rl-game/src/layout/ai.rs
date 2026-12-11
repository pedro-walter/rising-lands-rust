//! The AI's task pool, its squads and its per-clan settings ([`crate::ai`]). Offsets come from
//! the ports in P3-010; roles are *unverified* unless a field says otherwise.

use rl_mem::{Array, Global, view};

view! {
    /// A list header: the index of the first record, the number of records, the record size and
    /// the base address. Records are linked by the dword at their start, -1 at the end
    /// ([`crate::ai::lists`]).
    pub ListHeader, stride 0x10 {
        head: i32 @ 0x0,
        len: i32 @ 0x4,
        stride: i32 @ 0x8,
        base: u32 @ 0xc,
    }
}

/// Five list headers over the [`Task`] records: `0x47d220` links every record into the first
/// and leaves the other four empty.
pub const TASK_LISTS: u32 = 0x5148b0;

view! {
    /// An AI task, 0x60 bytes, 100 of them (`0x47d220` links them).
    pub Task @ 0x512320, stride 0x60 {
        /// The next task of the same list, -1 at the end.
        next: i32 @ 0x0,
        /// Cleared by [`crate::ai::tasks::reset`].
        w14: u32 @ 0x14,
        /// Six keys that [`crate::ai::tasks::find`] compares.
        keys: [u32; 6] @ 0x18,
        /// Set by [`crate::ai::tasks::reset`].
        value: u32 @ 0x54,
        /// The task kind.
        kind: u16 @ 0x5a,
        b5e: u8 @ 0x5e,
        b5f: u8 @ 0x5f,
    }
}

view! {
    /// An AI squad, 0x20 bytes, 100 of them ([`crate::ai::squads`]).
    pub Squad @ 0x51a9e0, stride 0x20, count 100 {
        /// The next squad of the same clan and kind, -1 at the end.
        next: i32 @ 0x0,
        /// The next squad of the clan's kind-20 list (those waiting for a unit), -1 at the end.
        d4: i32 @ 0x4,
        /// The task that waits for the squad, -1 for none.
        d8: i32 @ 0x8,
        dc: i32 @ 0xc,
        /// The first unit (linked by `Unit::squad_next`), 0xffff when empty.
        first_unit: u16 @ 0x10,
        /// The number of units.
        units: u16 @ 0x12,
        /// The most units it is to have, 0x7fff from the start ([`crate::ai::squad_moves::set_limit`]).
        w14: u16 @ 0x14,
        /// Which event handlers it uses ([`crate::ai::squad_moves::set_handlers`]), 0xffff for none.
        w16: u16 @ 0x16,
        /// Nonzero while allocated.
        used: u8 @ 0x18,
        /// The kind it was allocated for.
        kind: u8 @ 0x19,
        /// The unit type it waits for, 0xff for none.
        b1a: u8 @ 0x1a,
        /// From [`SQUAD_KIND_BYTE`] at allocation.
        b1b: u8 @ 0x1b,
        /// The messages its task waits for ([`crate::ai::squad_moves::wait_message`]).
        d1c: u32 @ 0x1c,
    }
}

/// Where [`crate::ai::squads::alloc`] starts looking for a free squad.
pub const SQUAD_NEXT_FREE: Global<i32> = Global::new(0x51b660);
/// The first squad of each clan and kind, -1 when none: `clan * 24 + kind`.
pub const SQUAD_HEADS: Array<i32> = Array::new(0x51b664, 96);
/// Squad kinds per clan in [`SQUAD_HEADS`].
pub const SQUAD_KINDS: u32 = 24;
/// The squad and unit of the member walk ([`crate::ai::squads::first_unit`]).
pub const SQUAD_WALK_REC: Global<u32> = Global::new(0x51b844);
pub const SQUAD_WALK_UNIT: Global<u16> = Global::new(0x51b848);
/// A byte per squad kind (dword stride) copied into [`Squad::b1b`].
pub const SQUAD_KIND_BYTE: u32 = 0x498ec4;
/// A bit mask per unit type (dword each) that `0x483685` tests.
pub const UNIT_TYPE_MASKS: Array<u32> = Array::new(0x4989f8, 26);

/// 20 bytes after [`crate::layout::players::ClanState`], cleared by `0x48134c`.
pub const CLAN_STATE_TAIL: Array<u8> = Array::new(0x51a9cc, 20);

view! {
    /// Per-clan AI settings, 0x7c bytes.
    pub AiClan @ 0x51b84c, stride 0x7c, count 4 {
        /// Counters by index (`0x484b76`).
        words: [u16; 0x2c] @ 0x0,
        /// From [`AI_PHASE_A`] by [`crate::ai::set_phase_a`].
        phase_value: u32 @ 0x58,
        /// The phase last set.
        phase: i32 @ 0x64,
        d6c: u32 @ 0x6c,
    }
}

view! {
    /// More per-clan AI settings, 0xa8 bytes.
    pub AiClanB @ 0x51ba6c, stride 0xa8, count 4 {
        /// Four dwords from [`AI_PHASE_QUADS`].
        quad: [u32; 4] @ 0x0,
        /// From [`AI_PHASE_B`].
        d10: u32 @ 0x10,
        /// From [`AI_PHASE_C`].
        d18: u32 @ 0x18,
        d1c: u32 @ 0x1c,
        /// Eight words, 0xffff when free ([`crate::ai::zones::add_slot`]).
        slots: [u16; 8] @ 0x5c,
    }
}

view! {
    /// Per-clan AI zones, 0x1144 bytes from `0x51bcfc` (which is inside [`AiClanB`] record 3:
    /// which of the two strides is right for clan 3 is *unverified*).
    pub AiClanC @ 0x51bcfc, stride 0x1144, count 4 {
        /// From [`AI_ZONE_TABLE_A`] by [`crate::ai::zones::set_params`].
        d0: u32 @ 0x0,
        /// From [`AI_ZONE_TABLE_B`].
        d8: u32 @ 0x8,
    }
}

view! {
    /// One of the 16 zones of an [`AiClanC`] record, from its `+0x28`.
    pub AiZone, stride 0x110 {
        /// The squad linked to it, -1 for none.
        squad: u32 @ 0x0,
        /// The centre tile (`y << 8 | x`), -1 when the zone is free.
        tile: u32 @ 0x4,
        /// The task that waits for the battle there, -1 for none ([`crate::ai::war::set_wait`]).
        task: u32 @ 0x8,
        /// The half width of the square.
        radius: u16 @ 0xc,
        /// Cleared when the zone is taken.
        w0e: u16 @ 0xe,
    }
}

/// Zones per clan, and where they start in [`AiClanC`].
pub const AI_ZONES: u32 = 16;
pub const AI_ZONES_OFFSET: u32 = 0x28;

/// The zone `i` of `clan`.
pub const fn ai_zone(clan: u32, i: u32) -> AiZone {
    AiZone::from_addr(AiClanC::at(clan).addr.wrapping_add(AI_ZONES_OFFSET)).offset(i as i32)
}

/// Two tables of five dwords indexed by a signed byte ([`crate::ai::zones::set_params`]).
pub const AI_ZONE_TABLE_A: u32 = 0x498cb0;
pub const AI_ZONE_TABLE_B: u32 = 0x498cc4;

/// The seed of the AI's own Park-Miller generator ([`crate::ai::zones::rand`]).
pub const AI_RNG_SEED: rl_mem::Global<u32> = rl_mem::Global::new(0x498db4);

/// Phase tables, a dword (or four for the quads) per phase.
pub const AI_PHASE_A: u32 = 0x498c10;
pub const AI_PHASE_B: u32 = 0x498c38;
pub const AI_PHASE_C: u32 = 0x498c4c;
pub const AI_PHASE_QUADS: u32 = 0x498c60;
