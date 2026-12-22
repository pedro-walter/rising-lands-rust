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
        /// The next task that waits for the same thing ([`AiEcon::waiting`], [`AiClan::waiting`]), -1 at
        /// the end.
        next_waiting: i32 @ 0x8,
        /// What the task waits for: an amount of the stock ([`AiEcon::waiting`]) or the subject of an
        /// event ([`AiClan::waiting`]).
        wanted: u32 @ 0x10,
        /// Cleared by [`crate::ai::tasks::reset`].
        w14: u32 @ 0x14,
        /// Six keys that [`crate::ai::tasks::find`] compares.
        keys: [u32; 6] @ 0x18,
        /// Set by [`crate::ai::tasks::reset`].
        value: u32 @ 0x54,
        /// The task kind.
        kind: u16 @ 0x5a,
        /// Which stock [`Task::wanted`] is of (0 food, 1 stone, 2 metal), or a bit per kind of event;
        /// 0xff when it waits for nothing.
        wanted_kind: u8 @ 0x5d,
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
/// The first squad of each clan (the monsters, clan 4, included) and kind, -1 when none:
/// `clan * 24 + kind`.
pub const SQUAD_HEADS: Array<i32> = Array::new(0x51b664, 5 * 24);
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
        /// The squads of kinds 11 and 10 that [`crate::ai::economy::scan_buildings`] takes, -1 for none.
        squad_11: i32 @ 0x5c,
        squad_10: i32 @ 0x60,
        /// The phase last set.
        phase: i32 @ 0x64,
        /// The first task that waits for an event of the clan's buildings, -1 for none.
        waiting: i32 @ 0x68,
        /// The number of buildings.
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
    /// The AI's economy per clan ([`crate::ai::economy`]). [`AiClanB`] is the same record from +0x30
    /// on: its `quad[0]` is the food the clan wants to have, its `d10` the ticks between two steps,
    /// its `d18` the growth of the food that is enough, and its `d1c` how it stands (0 to 3).
    pub AiEcon @ 0x51ba3c, stride 0xa8, count 4 {
        /// Food, stone and metal in stock at the last step, and a 0.
        stock: [u32; 4] @ 0x0,
        /// The same at the step before.
        before: [u32; 4] @ 0x10,
        /// What the released tasks took of each (counted down from 0).
        taken: [u32; 3] @ 0x20,
        /// The first task that waits for stock, -1 for none.
        waiting: i32 @ 0x44,
        /// Pairs of dwords: the subject of a task of kind 0xd, and -1 where there is none.
        sites: [u32; 10] @ 0x54,
        d7c: i32 @ 0x7c,
        d80: i32 @ 0x80,
        /// The pair of [`AiEcon::sites`] whose turn it is, and nonzero when there is any.
        site_next: u32 @ 0x84,
        site_count: u32 @ 0x88,
        /// Set once the first storage and the first building of type 4 started their tasks.
        opened_3: u8 @ 0x9c,
        opened_4: u8 @ 0x9d,
    }
}

/// How many pairs of [`AiEcon::sites`] take turns (2 to 5, shared by the clans).
pub const AI_SITES: Global<u32> = Global::new(0x51bcf0);
/// The six tuning values before and after [`AI_SITES`] (`0x484bc4`): it is the last.
pub const AI_RADII: Array<u32> = Array::new(0x51bcdc, 6);
/// Two weights after them.
pub const AI_WEIGHTS: Array<u32> = Array::new(0x51bcf4, 2);

view! {
    /// Per-clan AI zones, 0x1144 bytes from `0x51bcfc` (which is inside [`AiClanB`] record 3:
    /// which of the two strides is right for clan 3 is *unverified*).
    pub AiClanC @ 0x51bcfc, stride 0x1144, count 4 {
        /// From [`AI_ZONE_TABLE_A`] by [`crate::ai::zones::set_params`].
        d0: u32 @ 0x0,
        /// The squad of kind 9 ([`crate::ai::control::init_zones`]).
        squad: i32 @ 0x4,
        /// From [`AI_ZONE_TABLE_B`].
        d8: u32 @ 0x8,
        /// The unit type last picked from each of [`TRAIN_LISTS`], 0xff for none.
        last_picked: [u32; 3] @ 0xc,
        /// What the planner did last (`0x4866d7`).
        plan: u32 @ 0x18,
        /// A flag per unit type: the clan may train it now ([`crate::ai::control::pick_unit_to_train`]).
        train: [u8; 26] @ 0x1128,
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

view! {
    /// An entry of a zone's target list ([`zone_target`]); [`AiZone::w0e`] counts them, 32 at most.
    pub ZoneTarget, stride 8 {
        /// A unit slot, or a building with bit 15 set.
        id: u16 @ 0x0,
        /// The damage per blow of the units sent against it, summed.
        sent: u16 @ 0x2,
        /// What the target is worth ([`AI_UNIT_VALUES`], [`AI_BUILDING_VALUES`]).
        value: u16 @ 0x4,
    }
}

/// Target `i` of zone `zone` of `clan`.
pub const fn zone_target(clan: u32, zone: u32, i: u32) -> ZoneTarget {
    ZoneTarget::from_addr(ai_zone(clan, zone).addr + 0x10).offset(i as i32)
}

/// The value of a unit type and of a building type to the AI.
pub const AI_UNIT_VALUES: Array<u32> = Array::new(0x498cf4, 26);
pub const AI_BUILDING_VALUES: Array<u32> = Array::new(0x498d5c, 22);
/// The lists of (unit type, building type it needs) byte pairs, ended by 0xff, that the planner
/// picks a unit to train from, in its order.
pub const TRAIN_LISTS: [u32; 3] = [0x498cd8, 0x498cec, 0x498ce0];
/// What the planner (`0x4866d7`) compares: its strength for an attack at level 3 and for any, the
/// stock and the strength of the enemy; and the ticks between two of its periodic tasks.
pub const AI_BIG_ATTACK: Global<u32> = Global::new(0x521350);
pub const AI_SMALL_ATTACK: Global<u32> = Global::new(0x521354);
pub const AI_MIN_STOCK: Global<u32> = Global::new(0x521358);
pub const AI_MIN_DEFENCE: Global<u32> = Global::new(0x521360);
pub const AI_TASK_PERIOD: Global<u32> = Global::new(0x521364);
/// The build list of each phase: a pointer to 22 (building type, how many) byte pairs.
pub const AI_BUILD_LISTS: Array<u32> = Array::new(0x498c24, 4);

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

/// The building sites the map lays out for the AI ([`crate::ai::ghosts`]): how many there are, then per
/// site its tile (0xffff when unused), a dword with a bit per building type or clan that may not use
/// it, and the clan that claimed it (0xff when free).
pub const SITE_COUNT: Global<u16> = Global::new(0x50b18c);
pub const SITE_TILES: Array<u16> = Array::new(0x50b18e, 750);
pub const SITE_MASKS: Array<u32> = Array::new(0x50b76c, 750);
pub const SITE_OCCUPANTS: Array<u8> = Array::new(0x50c324, 750);

/// The header of the list of free tasks, before the five of [`TASK_LISTS`].
pub const TASKS_HEADER: ListHeader = ListHeader::from_addr(0x5148a0);

view! {
    /// A node of the AI's script, 0x4b0 at most. Only the field the loader looks at.
    pub ScriptNode @ 0x514910, stride 0x14, count 0x4b0 {
        /// The routine of the node; in the file, with the top bit set, the offset of its name.
        routine: u32 @ 0x0,
    }
}
/// The first node of each task kind, right behind the nodes.
pub const SCRIPT_ENTRIES: Array<u16> = Array::new(0x51a720, 0x40);
/// The number of nodes, without the first four.
pub const SCRIPT_NODE_COUNT: Global<u32> = Global::new(0x514900);
/// Pairs of dwords (the address of a name, the routine), ended by a 0.
pub const SCRIPT_NAMES: Array<u32> = Array::new(0x498454, 2);
/// Four rows of 100 words. Role *unverified*.
pub const WORD_ROWS: Array<u16> = Array::new(0x511ffc, 400);
