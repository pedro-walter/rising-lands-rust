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

impl ListHeader {
    /// The record `i` of the table that the list is over.
    pub fn entry<M: rl_mem::Mem + ?Sized>(self, m: &M, i: i32) -> ListEntry {
        ListEntry::from_addr((self.stride(m).wrapping_mul(i) as u32).wrapping_add(self.base(m)))
    }
}

view! {
    /// What a record of any [`ListHeader`] starts with. The stride is the header's, not this one.
    pub ListEntry, stride 0x4 {
        /// The index of the next record, -1 at the end.
        next: i32 @ 0x0,
    }
}

/// Five list headers over the [`Task`] records, one per clan and one for the monsters ([`task_list`]).
/// `0x47d220` leaves them empty.
pub const TASK_LISTS: u32 = 0x5148b0;

/// The header of the task list of `clan` (4: the monsters).
pub const fn task_list(clan: u32) -> ListHeader {
    ListHeader::from_addr(TASK_LISTS).offset(clan as i32)
}

view! {
    /// An AI task, 0x60 bytes, 100 of them (`0x47d220` links them).
    pub Task @ 0x512320, stride 0x60 {
        /// The next task of the same list, -1 at the end.
        next: i32 @ 0x0,
        /// The task that started it, which goes on when it ends; -1 for none.
        parent: u32 @ 0x4,
        /// The next task that waits for the same thing ([`AiEcon::waiting`], [`AiClan::waiting`]), -1 at
        /// the end.
        next_waiting: i32 @ 0x8,
        /// The script node it is at ([`ScriptNode`]).
        node: u32 @ 0xc,
        /// What the task waits for: an amount of the stock ([`AiEcon::waiting`]) or the subject of an
        /// event ([`AiClan::waiting`]).
        wanted: u32 @ 0x10,
        /// The runs it still waits ([`crate::ai::tasks::sleep`]), 0 for no limit. Cleared by
        /// [`crate::ai::tasks::reset`].
        w14: u32 @ 0x14,
        /// Six keys that [`crate::ai::tasks::find`] compares.
        keys: [u32; 6] @ 0x18,
        /// The values its script works with, numbered from 1 there ([`ScriptNode::flags`]). The first six
        /// are the keys.
        values: [u32; 15] @ 0x18,
        /// What it goes on with after a wait: the result of its sub-task, or what
        /// [`crate::ai::tasks::reset`] was given.
        value: u32 @ 0x54,
        /// The command of the sub-task it started, whose result is then not stored.
        sub_command: u16 @ 0x58,
        /// The task kind.
        kind: u16 @ 0x5a,
        /// The number of its list: the clan, 4 for the monsters.
        clan: u8 @ 0x5c,
        /// Which stock [`Task::wanted`] is of (0 food, 1 stone, 2 metal), or a bit per kind of event;
        /// 0xff when it waits for nothing.
        wanted_kind: u8 @ 0x5d,
        /// 0 it runs, 1 it waits, 2 it rests (fix C46).
        b5e: u8 @ 0x5e,
        /// Set when it is to go on with [`Task::value`] as the result of its node.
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
        /// The number of its battle ([`ai_zone`]), -1 for none.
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
        /// From [`SQUAD_KIND_BYTES`] at allocation.
        b1b: u8 @ 0x1b,
        /// The messages its task waits for ([`crate::ai::squad_moves::wait_message`]).
        d1c: u32 @ 0x1c,
        /// The lowest byte of [`Squad::d1c`].
        d1c_low: u8 @ 0x1c,
    }
}

/// Per [`Squad::w16`], a pointer to the squad's reaction rules, 12 bytes each, ended by a first byte of 0xff
/// ([`crate::ai::unit_events::unit_state_changed`]). The length is *unverified*.
pub const REACTION_TABLES: Array<u32> = Array::new(0x498b38, 7);

/// Where [`crate::ai::squads::alloc`] starts looking for a free squad.
pub const SQUAD_NEXT_FREE: Global<i32> = Global::new(0x51b660);
/// The first squad of each clan (the monsters, clan 4, included) and kind, -1 when none:
/// `clan * 24 + kind`.
pub const SQUAD_HEADS: Array<i32> = Array::new(0x51b664, 5 * 24);
/// Squad kinds per clan in [`SQUAD_HEADS`].
pub const SQUAD_KINDS: u32 = 24;

/// Where [`SQUAD_HEADS`] has the first squad of `clan` and `kind` (not range checked).
pub const fn squad_head(clan: u32, kind: u32) -> u32 {
    clan.wrapping_mul(SQUAD_KINDS).wrapping_add(kind)
}
/// The squad and unit of the member walk ([`crate::ai::squads::first_unit`]).
pub const SQUAD_WALK_REC: Global<u32> = Global::new(0x51b844);
pub const SQUAD_WALK_UNIT: Global<u16> = Global::new(0x51b848);
/// Per squad kind, the address of its [`SquadHandlers`]. That of kind 0 points at no such table.
pub const HANDLER_TABLES: Array<u32> = Array::new(0x498e94, 12);

view! {
    /// What a squad of a kind does at an event of one of its units ([`crate::ai::planner::unit_event`], which
    /// has the number of each): the address of a function, 0 for nothing. [`crate::ai::routines::HANDLERS`].
    pub SquadHandlers, stride 0x14 {
        event_48: u32 @ 0x0,
        event_4a: u32 @ 0x4,
        event_49: u32 @ 0x8,
        event_4c: u32 @ 0xc,
        event_4b: u32 @ 0x10,
    }
}

/// A byte per squad kind, four bytes apart, copied into [`Squad::b1b`].
pub const SQUAD_KIND_BYTES: Array<u8> = Array::new(0x498ec4, 20 * 4);
/// A bit mask per unit type (dword each) that `0x483685` tests.
pub const UNIT_TYPE_MASKS: Array<u32> = Array::new(0x4989f8, 26);
/// The same byte by byte, four per type.
pub const UNIT_TYPE_MASK_BYTES: Array<u8> = Array::new(0x4989f8, 26 * 4);

/// 20 bytes after [`crate::layout::players::ClanState`], cleared by `0x48134c`: a byte per footprint
/// ([`crate::layout::map::Footprint`]), nonzero while no mine is to be looked for there.
pub const CLAN_STATE_TAIL: Array<u8> = Array::new(0x51a9cc, 20);

view! {
    /// Per-clan AI settings, 0x7c bytes.
    pub AiClan @ 0x51b84c, stride 0x7c, count 4 {
        /// Counters by index (`0x484b76`).
        words: [u16; 0x2c] @ 0x0,
        /// The second half of the counters: the buildings of each type under way.
        under_way: [u16; 22] @ 0x2c,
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
    /// its `d18` the growth of the food that is enough, and its `d1c` how it stands (0 to 3). Here they are
    /// `food_wanted`, `interval`, `food_growth` and `standing`.
    pub AiEcon @ 0x51ba3c, stride 0xa8, count 4 {
        /// Food, stone and metal in stock at the last step, and a 0.
        stock: [u32; 4] @ 0x0,
        /// The same at the step before.
        before: [u32; 4] @ 0x10,
        /// What the tasks wait for of each: a request adds to it, a released task takes its share off.
        taken: [u32; 3] @ 0x20,
        food_wanted: u32 @ 0x30,
        interval: u32 @ 0x40,
        /// The first task that waits for stock, -1 for none.
        waiting: i32 @ 0x44,
        food_growth: u32 @ 0x48,
        standing: u32 @ 0x4c,
        /// Pairs of dwords, the fields the clan works: the squad (the subject of a task of kind 0xd) and
        /// the tile of its field, -1 where there is none.
        sites: [u32; 10] @ 0x54,
        /// The squad that works the clan's mine, and the mine; -1 for none.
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
/// The six tuning values that end with [`AI_SITES`] (`0x484bc4`): how far the searches for a field, a mine
/// and scrap go from a storage, the reach of the count of a field's value, and what that must be.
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
        /// The number of its targets ([`AiZone::target`]). Cleared when the zone is taken.
        target_count: u16 @ 0xe,
    }
}

impl AiZone {
    /// The entry `i` of the zone's target list (not range checked).
    pub const fn target(self, i: u32) -> ZoneTarget {
        ZoneTarget::from_addr(self.addr.wrapping_add(0x10)).offset(i as i32)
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
    /// An entry of a zone's target list ([`zone_target`]); [`AiZone::target_count`] counts them, 32 at most.
    pub ZoneTarget, stride 8 {
        /// A unit slot, or a building with bit 15 set.
        id: u16 @ 0x0,
        /// The damage per blow of the units sent against it, summed.
        sent: u16 @ 0x2,
        /// What the target is worth ([`AI_UNIT_VALUES`], [`AI_BUILDING_VALUES`]).
        value: u16 @ 0x4,
        /// The whole entry, for a copy.
        dwords: [u32; 2] @ 0x0,
    }
}

/// Target `i` of zone `zone` of `clan`.
pub const fn zone_target(clan: u32, zone: u32, i: u32) -> ZoneTarget {
    ai_zone(clan, zone).target(i)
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
/// These six as they are set (`0x48614c`), the fourth (`0x52135c`) of unknown purpose.
pub const AI_PLANNER_VALUES: Array<u32> = Array::new(0x521350, 6);
/// The build list of each phase: a pointer to 22 (building type, how many) byte pairs.
pub const AI_BUILD_LISTS: Array<u32> = Array::new(0x498c24, 4);

/// Two tables of five dwords indexed by a signed byte ([`crate::ai::zones::set_params`]).
pub const AI_ZONE_TABLE_A: Array<u32> = Array::new(0x498cb0, 5);
pub const AI_ZONE_TABLE_B: Array<u32> = Array::new(0x498cc4, 5);

/// The seed of the AI's own Park-Miller generator ([`crate::ai::zones::rand`]).
pub const AI_RNG_SEED: rl_mem::Global<u32> = rl_mem::Global::new(0x498db4);

/// Phase tables, a dword (or four for the quads) per phase.
pub const AI_PHASE_A: Array<u32> = Array::new(0x498c10, 5);
pub const AI_PHASE_B: Array<u32> = Array::new(0x498c38, 5);
pub const AI_PHASE_C: Array<u32> = Array::new(0x498c4c, 5);
pub const AI_PHASE_QUADS: Array<u32> = Array::new(0x498c60, 5 * 4);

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
    /// A node of the AI's script, 0x4b0 at most. `docs/re/AI.md`, "The script".
    pub ScriptNode @ 0x514910, stride 0x14, count 0x4b0 {
        /// The routine of the node, or a command (below 0x40) that starts a sub-task; in the file, with
        /// the top bit set, the offset of the routine's name.
        routine: u32 @ 0x0,
        /// The low word of [`ScriptNode::routine`]: the command of a sub-task.
        command: u16 @ 0x0,
        /// The top byte of [`ScriptNode::routine`].
        routine_top: u8 @ 0x3,
        /// Bits 0-3 the task value that takes the result (0 none), 4-7 the number of arguments, then four
        /// bits per argument: a task value, or 0 for [`ScriptNode::constant`].
        flags: u32 @ 0x4,
        /// The next node, and the one after the result -1: 1 ends the task well, 2 badly, 0 and 3 are errors.
        next: u32 @ 0x8,
        next_if_no: u32 @ 0xc,
        constant: u32 @ 0x10,
    }
}
/// The first node of each task kind, right behind the nodes.
pub const SCRIPT_ENTRIES: Array<u16> = Array::new(0x51a720, 0x40);
/// How many tasks are in use.
pub const TASKS_IN_USE: Global<u32> = Global::new(0x514904);
/// The number of nodes, without the first four.
pub const SCRIPT_NODE_COUNT: Global<u32> = Global::new(0x514900);
/// Pairs of dwords (the address of a name, the routine), ended by a 0.
pub const SCRIPT_NAMES: Array<u32> = Array::new(0x498454, 2);
/// Four rows of 100 words. Role *unverified*.
pub const WORD_ROWS: Array<u16> = Array::new(0x511ffc, 400);
