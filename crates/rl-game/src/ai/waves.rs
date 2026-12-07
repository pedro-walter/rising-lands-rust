//! Monster waves: where a wave unit appears, and the end of a pending order. `docs/re/AI.md`.

use crate::layout::TICK_COUNTER;
use crate::layout::map::{MAP_HEIGHT, MAP_WIDTH, TILE_FLAGS_PTR};
use crate::layout::waves::*;
use crate::port::{Ctx, Mem, Regs, port};

/// Whether a unit of `kind` may appear on `tile` (`y << 8 | x`, only the low word is used), by
/// its [`SPAWN_TEST`] class.
fn spawn_open(ctx: &Ctx, kind: u16, tile: u32) -> bool {
    let mask = if kind == 0x10 || kind == 0x11 { 2u8 } else { 1 };
    let flags = TILE_FLAGS_PTR.get(ctx);
    let blocked = |t: u32| ctx.rd8(flags.wrapping_add(t & 0xffff)) & mask != 0;
    match SPAWN_TEST.get(ctx, kind as u32) {
        0x1 => !blocked(tile),
        0x2 | 0x3 => {
            // The tile and its neighbours to the left, up-left and up; never on row or column 0.
            tile & 0xff != 0
                && (tile & 0xffff) >> 8 != 0
                && !blocked(tile)
                && !blocked(tile.wrapping_sub(1))
                && !blocked(tile.wrapping_sub(0x101))
                && !blocked(tile.wrapping_sub(0x100))
        }
        _ => true,
    }
}

/// Guest `0x479f20`: a tile near `tile` (`y << 8 | x` in the low word) where a unit of `kind`
/// may appear ([`spawn_open`]), searched on square rings of radius 1 to 29: the top row, the
/// bottom row, then the left and right columns. 0xffff when none, or when `tile` is off the
/// map.
///
/// Kept as the original does it: a column may reach `x == map width`; the side columns test
/// the tiles one row above the counter that bounds them (from the top corner to two rows short
/// of the bottom one), and bound that counter, which starts at `x - r + 1`, by the map height.
/// The tile is carried in 32-bit stack slots whose upper words are never set: the result's
/// upper word is whatever the caller left there (read from the stack below the entry ESP).
#[port(0x479f20, abi = "eax=tile:u32, edx=kind:u16 -> eax", check = 0x7eb1_bbec, clobbers = "eflags")]
pub fn find_spawn_tile(ctx: &mut Ctx, tile: u32, kind: u16) -> u32 {
    let x = (tile & 0xff) as i32;
    let y = ((tile & 0xffff) >> 8) as i32;
    let w = MAP_WIDTH.get(ctx) as i32;
    let h = MAP_HEIGHT.get(ctx) as i32;
    if w <= x || h <= y {
        return 0xffff;
    }
    // The original's frame: 0x80 bytes of locals below five saved registers. The stale words
    // are read only where the original reads them.
    let frame = ctx.sp().wrapping_sub(0x94);
    let stale = |ctx: &Ctx, off: u32| (ctx.rd16(frame.wrapping_add(off)) as u32) << 16;
    for r in 1..0x1e_i32 {
        let ru = r as u32;
        let base = tile.wrapping_sub(ru).wrapping_sub(stale(ctx, 0x62) | ((ru & 0xff) << 8));
        let row = |ctx: &Ctx, start: u32| -> Option<u32> {
            let mut t = start;
            for c in (x - r)..=(x + r) {
                if c >= 0 && c <= w && spawn_open(ctx, kind, t) {
                    return Some(t);
                }
                t = t.wrapping_add(1);
            }
            None
        };
        let column = |ctx: &Ctx, hi: u32, start: u16| -> Option<u32> {
            let mut word = start;
            for (yy, e) in (y - r + 1..).zip((x - r + 1)..(x + r)) {
                if yy >= 0 && e < h {
                    let t = stale(ctx, hi) | word as u32;
                    if spawn_open(ctx, kind, t) {
                        return Some(t);
                    }
                }
                word = word.wrapping_add(0x100);
            }
            None
        };
        if y - r >= 0
            && let Some(t) = row(ctx, base)
        {
            return t;
        }
        if y + r < h
            && let Some(t) = row(ctx, base.wrapping_add(stale(ctx, 0x7a) | (((2 * ru) & 0xff) << 8)))
        {
            return t;
        }
        if x - r >= 0
            && let Some(t) = column(ctx, 0x5a, base as u16)
        {
            return t;
        }
        if x + r < w
            && let Some(t) = column(ctx, 0x66, base.wrapping_add(2 * ru) as u16)
        {
            return t;
        }
    }
    0xffff
}

/// Guest `0x47b6db`: ends the pending order whose entry is `order[1]` (`order` points at two
/// dwords: an end kind and the entry). Kind 1 records the entry in [`MONSTER_LOST`] (up to 16),
/// kind 0 takes the order's counter off [`MONSTER_ORDER_TOTAL`]. The last order then fills the
/// gap and the count drops by one.
#[port(0x47b6db, abi = "eax=order:u32", check = 0xee13_010a, clobbers = "eax, eflags")]
pub fn end_order(ctx: &mut Ctx, order: u32) {
    let kind = ctx.rd32(order);
    let entry = ctx.rd32(order.wrapping_add(4));
    if kind == 1 {
        let n = MONSTER_LOST_COUNT.get(ctx);
        if n < 0x10 {
            MONSTER_LOST.set(ctx, n as u32, entry);
            MONSTER_LOST_COUNT.set(ctx, n + 1);
        }
    }
    let end = (MONSTER_QUEUE_COUNT.get(ctx) << 4) as i32;
    let mut i = 0i32;
    let mut off = 0i32;
    while off < end && MonsterOrder::at(i as u32).entry(ctx) != entry {
        off += 0x10;
        i += 1;
    }
    let count = |ctx: &Ctx| MONSTER_QUEUE_COUNT.get(ctx) as i32;
    if i < count(ctx) && kind == 0 {
        let c = MonsterOrder::at(i as u32).counter(ctx);
        let t = MONSTER_ORDER_TOTAL.get(ctx);
        MONSTER_ORDER_TOTAL.set(ctx, t.wrapping_sub(c));
    }
    if i < count(ctx).wrapping_sub(1) {
        let src = MonsterOrder::at((count(ctx) as u32).wrapping_sub(1)).addr;
        let dst = MonsterOrder::at(i as u32).addr;
        for k in 0..4 {
            let v = ctx.rd32(src + k * 4);
            ctx.wr32(dst + k * 4, v);
        }
    }
    let n = count(ctx);
    if i < n {
        MONSTER_QUEUE_COUNT.set(ctx, (n - 1) as u32);
    }
}

/// Wave timers (`0x50a9d0`, 12 bytes each), 100 slots when the INI sets them up.
const TIMERS: u32 = 0x50a9d0;
/// The flag byte, a count word and three dwords the monster INI sets (`0x50a9bc`..`0x50a9c8`).
const INI_FLAG: u32 = 0x50a9bc;
const INI_VALUES: u32 = 0x50a9c0;
/// A byte cleared when the squad is formed (`0x47af90`) and loaded with the save.
const WAVE_BYTE: u32 = 0x50a9cc;
/// The word after it: the number of wave timers kept in a save.
const TIMER_COUNT: u32 = 0x50a9ce;
/// Unit counts per wave level and unit type (`0x50af84`, 26 per level, 16 levels).
const UNITS: u32 = 0x50af84;
/// A byte per wave level: how many units of the level were counted (`0x50b124`).
const LEVEL_COUNTS: u32 = 0x50b124;
/// The two dwords set when the squad is formed.
const SQUAD_STATE: [u32; 2] = [0x50b17c, 0x50b180];

/// The four monster INI values: (the file, the section, the key, the default) addresses. The
/// first is a flag, the others are stored as dwords at [`INI_VALUES`].
const INI_PARAMS: [(u32, u32, u32, u32); 4] = [
    (0x494e4c, 0x494e64, 0x494e5a, 0),
    (0x494e6c, 0x494e8a, 0x494e7a, 5),
    (0x494e92, 0x494eac, 0x494ea0, 2),
    (0x494eb4, 0x494ed1, 0x494ec2, 2),
];

/// Reads the four values of [`INI_PARAMS`] and stores them (the first as a flag byte at
/// [`INI_FLAG`], the others as dwords from [`INI_VALUES`]).
fn read_ini_params(ctx: &mut Ctx) {
    for (i, (file, section, key, default)) in INI_PARAMS.into_iter().enumerate() {
        let (file, section, key) = (ctx.host_cstr(file), ctx.host_cstr(section), ctx.host_cstr(key));
        let v = ctx.host().win32.get_private_profile_int(&section, &key, default, &file);
        if i == 0 {
            ctx.wr8(INI_FLAG, (v != 0) as u8);
        } else {
            ctx.wr32(INI_VALUES + 4 * (i as u32 - 1), v);
        }
    }
}

/// Guest `0x47a601`: sets up the monster waves from the INI. The 100 wave timers at [`TIMERS`]
/// get both words 0xffff, the third word 0, a random level byte (`rand & 0xf`) and a zero
/// dword; then the four INI values ([`read_ini_params`]); the unit counts ([`UNITS`]) and
/// [`LEVEL_COUNTS`] are cleared; and for each of the 16 levels the line `[level]` (section name
/// at `0x494ed9` with the level number) is read as a comma separated list of group values, each
/// turning into a unit type through [`MONSTER_GROUP_KINDS`] and counted for that level.
#[port(0x47a601, abi = "", check = 0x46ac_1f3c, clobbers = "eax, eflags")]
pub fn load_ini(ctx: &mut Ctx) {
    for i in 0..100u32 {
        let t = TIMERS + 12 * i;
        ctx.wr16(t, 0xffff);
        ctx.wr16(t + 2, 0xffff);
        ctx.wr16(t + 4, 0);
        ctx.wr32(t + 8, 0);
        let r = crate::rng::rand(ctx);
        ctx.wr8(t + 6, (r & 0xf) as u8);
    }
    read_ini_params(ctx);
    for i in 0..0x1a0 {
        ctx.wr8(UNITS + i, 0);
    }
    for i in 0..0x10 {
        ctx.wr8(LEVEL_COUNTS + i, 0);
    }
    let file = ctx.host_cstr(0x494ee4);
    let (app, default) = (ctx.host_cstr(0x494ef3), ctx.host_cstr(0x494ef2));
    // Six saved registers and 0x11c bytes of locals: the line buffer, the section name at +0x100
    // and the scanned value at +0x118.
    ctx.with_stack(0x134, |ctx, frame| {
        let (line, name, out) = (frame, frame + 0x100, frame + 0x118);
        for level in 0..0x10u32 {
            ctx.call(0x48cfbb, Regs::default(), &[name, 0x494ed9, level]);
            let key = ctx.host_cstr(name);
            let (n, text) = ctx.host().win32.get_private_profile_string(&app, &key, &default, 0x100, &file);
            ctx.host_wr_bytes(line, &text);
            ctx.wr32(out, n);
            if n == 0 {
                continue;
            }
            let base = level * 0x1a;
            let mut at = line;
            loop {
                // The end of this entry: the next comma, or the end of the line.
                let mut p = at;
                let comma = loop {
                    match ctx.rd8(p) {
                        b',' => break Some(p),
                        0 => break None,
                        _ => p = p.wrapping_add(1),
                    }
                };
                let end = match comma {
                    Some(c) => c,
                    None => {
                        let mut e = line;
                        while ctx.rd8(e) != 0 {
                            e = e.wrapping_add(1);
                        }
                        e
                    }
                };
                let r = ctx.call(0x48c41c, Regs::default(), &[at, 0x494efb, out]);
                if r.eax == 1 {
                    let value = ctx.rd32(out);
                    let kind = ctx.rd8(MONSTER_GROUP_KINDS.addr.wrapping_add(value)) as u32;
                    ctx.wr32(out, kind);
                    let cell = UNITS.wrapping_add(base).wrapping_add(kind);
                    let v = ctx.rd8(cell);
                    ctx.wr8(cell, v.wrapping_add(1));
                    let c = ctx.rd8(LEVEL_COUNTS + level);
                    ctx.wr8(LEVEL_COUNTS + level, c.wrapping_add(1));
                }
                at = end.wrapping_add(1);
                if comma.is_none() {
                    break;
                }
            }
        }
    });
}

/// Guest `0x47b796`: loads the monster state of a save: the four INI values ([`read_ini_params`]),
/// then from the open file the tick counter of the save, the byte at [`WAVE_BYTE`], the queue
/// count, the order total, the timer count, the lost count, the queue (0x40 bytes), the timers
/// (0x4b0), the lost list (0x40) and the unit counts (0x1a0). The third dword of each of the
/// saved number of timers is moved by the ticks that passed since the save.
#[port(0x47b796, abi = "", check = 0x9a12_9bba, clobbers = "eax, eflags")]
pub fn load_save(ctx: &mut Ctx) {
    read_ini_params(ctx);
    // Three saved registers and four bytes of locals: the tick counter of the save.
    ctx.with_stack(0x10, |ctx, saved| {
        for (buf, n) in save_blocks(saved) {
            crate::savefile::read(ctx, buf, n);
        }
        let diff = TICK_COUNTER.get(ctx).wrapping_sub(ctx.rd32(saved));
        let count = ctx.rd16(TIMER_COUNT) as i32;
        for i in 0..count {
            let a = (TIMERS + 8).wrapping_add((i as u32).wrapping_mul(12));
            let v = ctx.rd32(a);
            ctx.wr32(a, v.wrapping_add(diff));
        }
    });
}

/// Guest `0x47b8e8`: writes the monster state to the open file, in the order [`load_save`]
/// reads it.
#[port(0x47b8e8, abi = "", check = 0x60b1_e32d, clobbers = "eax, eflags")]
pub fn save(ctx: &mut Ctx) {
    for (buf, n) in save_blocks(TICK_COUNTER.addr) {
        crate::savefile::write(ctx, buf, n);
    }
}

/// The blocks of the monster save, in file order; the first is the tick counter (at `first`).
fn save_blocks(first: u32) -> [(u32, u32); 10] {
    [
        (first, 4),
        (WAVE_BYTE, 1),
        (MONSTER_QUEUE_COUNT.addr, 4),
        (MONSTER_ORDER_TOTAL.addr, 4),
        (TIMER_COUNT, 2),
        (MONSTER_LOST_COUNT.addr, 1),
        (MonsterOrder::BASE, 0x40),
        (TIMERS, 0x4b0),
        (MONSTER_LOST.addr, 0x40),
        (UNITS, 0x1a0),
    ]
}

/// Records `squad` in the lost list when there is room (the count is a byte).
fn push_lost(ctx: &mut Ctx, squad: u32) {
    let n = MONSTER_LOST_COUNT.get(ctx);
    MONSTER_LOST.set(ctx, n as u32, squad);
    MONSTER_LOST_COUNT.set(ctx, n.wrapping_add(1));
}

/// Guest `0x47af90`: gathers the monsters at the start of a map into squads of clan 4. Clears the
/// wave byte, the queue count, the lost count and the order total, allocates a squad (kind 0x10)
/// and puts into it every active unit slot (0 to 0x31f) of unit kinds 0x14 to 0x18, giving them to
/// clan 4 and counting them in the order total. On mission 0x17 that squad is the only one and is
/// recorded as lost. Otherwise the levels with units are ordered by their count, largest first
/// (the first of equal counts stays first), and for each, while the total is under 0x32 and the
/// lost list under 0x10, new squads are filled with the units of each type in the order of the
/// level's wave table, taken from the first squad ([`SQUAD_STATE`] is then set to 0xffff and 3).
/// An empty squad is freed, another is recorded as lost.
#[port(0x47af90, abi = "", check = 0x4ab0_a2b6, clobbers = "eax, eflags")]
pub fn form_squads(ctx: &mut Ctx) {
    use crate::ai::squads;
    ctx.wr8(WAVE_BYTE, 0);
    MONSTER_QUEUE_COUNT.set(ctx, 0);
    MONSTER_LOST_COUNT.set(ctx, 0);
    MONSTER_ORDER_TOTAL.set(ctx, 0);
    let first = squads::alloc(ctx, 4, 0x10);
    if first == -1 {
        return;
    }
    let first = first as u32;
    for slot in 0..0x320u32 {
        let slot = slot as u16;
        if crate::units::ops::is_active_reg(ctx, slot) & 0xff == 0 {
            continue;
        }
        let kind = crate::units::kind(ctx, slot).0 & 0xff;
        if crate::units::kinds::class_14_18(ctx, kind as u8) == 0 {
            continue;
        }
        squads::add_unit(ctx, first, slot);
        crate::units::ops::set_owner(ctx, slot, 4);
        let n = MONSTER_ORDER_TOTAL.get(ctx);
        MONSTER_ORDER_TOTAL.set(ctx, n.wrapping_add(1));
    }
    if crate::campaign::mission(ctx).0 == 0x17 {
        push_lost(ctx, first);
        return;
    }
    // The levels that have units, with their counts.
    let mut counts = [0u8; 16];
    let mut levels = [0u8; 16];
    let mut n = 0usize;
    for level in 0..16u32 {
        let c = ctx.rd8(LEVEL_COUNTS + level);
        if c != 0 {
            levels[n] = level as u8;
            counts[n] = c;
            n += 1;
        }
    }
    for i in 0..n.saturating_sub(1) {
        for j in i + 1..n {
            if counts[j] > counts[i] {
                counts.swap(i, j);
                levels.swap(i, j);
            }
        }
    }
    let mut k = 0usize;
    while k < n && MONSTER_ORDER_TOTAL.get(ctx) < 0x32 && (MONSTER_LOST_COUNT.get(ctx) as u32) < 0x10 {
        let mut again = true;
        'level: while again && MONSTER_ORDER_TOTAL.get(ctx) < 0x32 && (MONSTER_LOST_COUNT.get(ctx) as u32) < 0x10 {
            let squad = squads::alloc(ctx, 4, 0x10);
            if squad == -1 {
                break 'level;
            }
            let squad = squad as u32;
            let mut kind = 0u32;
            while kind < 0x1a && MONSTER_ORDER_TOTAL.get(ctx) < 0x32 {
                let wanted = ctx.rd8(UNITS + levels[k] as u32 * 0x1a + kind) as u32;
                let mut taken = 0u32;
                while taken < wanted {
                    let slot = squads::find_kind_in(ctx, kind, first) & 0xffff;
                    if slot == 0xffff {
                        again = false;
                        break;
                    }
                    squads::remove_unit(ctx, first, slot as u16);
                    taken += 1;
                    squads::add_unit(ctx, squad, slot as u16);
                }
                kind += 1;
            }
            if squads::first_unit(ctx, squad) & 0xffff == 0xffff {
                squads::free(ctx, 4, squad as i32);
                continue;
            }
            if MONSTER_LOST_COUNT.get(ctx) >= 0x10 {
                break 'level;
            }
            push_lost(ctx, squad);
        }
        k += 1;
    }
    if squads::first_unit(ctx, first) & 0xffff == 0xffff {
        squads::free(ctx, 4, first as i32);
    } else if MONSTER_LOST_COUNT.get(ctx) < 0x10 {
        push_lost(ctx, first);
    }
    ctx.wr32(SQUAD_STATE[1], 0xffff);
    ctx.wr32(SQUAD_STATE[0], 3);
}

/// Guest `0x47a81d`: a wave of `level` (0xff: none) appears around `tile` (low word), when the
/// order total is under 0x32 and the lost list under 0x10 and a squad of clan 4 (kind 0x10) can
/// be allocated. For each unit type 0 to 0x19, [`WAVE_UNITS`]`[level * 26 + type]` times: a
/// tile where the type may appear ([`find_spawn_tile`]), a new unit of that type there
/// ([`crate::units::init::spawn`]) given to clan 4, counted in the order total and placed on the
/// map, an effect on its tile (0x1f or 0x20 by a draw of the RNG) and the unit joins the squad.
/// A missing tile or slot just skips that unit. The squad is then recorded as lost.
#[port(0x47a81d, abi = "eax=tile:u32, edx=level:u8", check = 0xbfcb_d896, clobbers = "eax, edx, eflags")]
pub fn spawn_wave(ctx: &mut Ctx, tile: u32, level: u8) {
    use crate::ai::squads;
    use crate::layout::units::UNITS_PTR;
    // The frame: 5 saved registers and 0x10 bytes of locals (the tile, the count of the current
    // type, the type and the level).
    ctx.with_stack(0x24, |ctx, esp| {
        ctx.wr32(esp, tile);
        ctx.wr8(esp + 0xc, level);
        if level == 0xff || (MONSTER_ORDER_TOTAL.get(ctx) as i32) >= 0x32 || MONSTER_LOST_COUNT.get(ctx) >= 0x10 {
            return;
        }
        let squad = ctx.direct(|ctx| squads::alloc(ctx, 4, 0x10));
        if squad == -1 {
            return;
        }
        let squad = squad as u32;
        for kind in 0..0x1au32 {
            ctx.wr32(esp + 8, kind);
            let count = ctx.rd8(UNITS + level as u32 * 0x1a + kind) as u32;
            ctx.wr32(esp + 4, count);
            for _ in 0..count {
                // With its return address slot: the callee reads the stack below its frame.
                let at = ctx.direct(|ctx| find_spawn_tile(ctx, tile & 0xffff, kind as u16)) & 0xffff;
                if at == 0xffff {
                    continue;
                }
                let slot = ctx.direct(|ctx| crate::units::init::spawn(ctx, at, 1, kind as u8, 4)) & 0xffff;
                if slot == 0xffff {
                    continue;
                }
                let slot = slot as u16;
                MONSTER_ORDER_TOTAL.set(ctx, MONSTER_ORDER_TOTAL.get(ctx).wrapping_add(1));
                ctx.direct(|ctx| crate::units::ops::set_owner(ctx, slot, 4));
                ctx.direct(|ctx| crate::units::lifecycle::place_on_map(ctx, slot));
                let rec = UNITS_PTR.get(ctx).wrapping_add(slot as u32 * 0x114);
                let effect = if ctx.direct(|ctx| crate::rng::rand(ctx)) & 1 == 0 { 0x20 } else { 0x1f };
                let at = ctx.rd16(rec + 8);
                crate::projectiles::spawn_pushed(ctx, effect, at, at, 0, [0; 5]);
                ctx.direct(|ctx| squads::add_unit(ctx, squad, slot));
            }
        }
        push_lost(ctx, squad);
    });
}

/// The pending-action queue holds 16 records (F04, `docs/FIXES.md`; the original exe said 50).
/// PIN: relax this to 50 once `WAVE_UNITS` (0x50af84) is no longer in the guest records' path. Records
/// 16..50 overlap that table in guest memory, so the cap cannot move before the table does. Owner asked
/// for the relaxation; the F04 row in docs/FIXES.md changes with it.
const QUEUE_CAP: i32 = 16;

/// Guest `0x47a99a`: files `kind` for the squad `squad` and `tile` in the pending-action queue
/// ([`MonsterOrder`]). When the queue has an order for the same tile and kind, the squad's units
/// are added to its counter and every one of them leaves the squad for the order's squad: kind
/// 0x30 makes them attack what stands on the tile (the occupant's unit slot, or none), any
/// other kind sends them to the tile; then the squad's zone task ([`AiClanC`] zone) is reset.
/// Else a new record is made for the squad: kind 0x31 with a timer of 0x1c2, any other with the
/// id of a task ([`tasks::add`], kind `kind`, keys the squad, `tile` and `extra`) as its timer.
/// 0 (and nothing done) when the squad does not exist or the queue is full; else 1.
#[port(
    0x47a99a,
    abi = "eax=kind:u32, edx=squad:u32, ebx=tile:u16, ecx=extra:u16 -> al",
    check = 0x984b_9de0,
    clobbers = "edx, ebx, ecx, eflags"
)]
pub fn queue_order(ctx: &mut Ctx, kind: u32, squad: u32, tile: u16, extra: u16) -> u8 {
    use crate::layout::ai::Squad;
    let sq = squad.wrapping_shl(5).wrapping_add(Squad::BASE);
    if sq == 0 {
        return 0;
    }
    let order = |i: u32| MonsterOrder::BASE.wrapping_add(i << 4);
    // The record of the same tile and kind.
    let end = (MONSTER_QUEUE_COUNT.get(ctx) << 4) as i32;
    let mut found = None;
    let (mut off, mut i) = (0i32, 0u32);
    while off < end {
        let o = order(i);
        if ctx.rd16(o.wrapping_add(0xc)) == tile && ctx.rd16(o.wrapping_add(0xe)) as u32 == kind {
            found = Some(i);
            break;
        }
        off += 0x10;
        i += 1;
    }
    if let Some(i) = found {
        let o = order(i);
        let units = ctx.rd16(sq.wrapping_add(0x12)) as u32;
        ctx.wr32(o, ctx.rd32(o).wrapping_add(units));
        while ctx.rd16(sq.wrapping_add(0x12)) != 0 {
            let unit = crate::ai::squads::first_unit(ctx, squad) & 0xffff;
            crate::ai::squads::remove_unit(ctx, squad, unit as u16);
            let to = ctx.rd32(o.wrapping_add(4));
            crate::ai::squads::add_unit(ctx, to, unit as u16);
            if kind == 0x30 {
                let at = crate::layout::map::TILE_OCCUPANT_PTR.get(ctx).wrapping_add(2 * tile as u32);
                let target =
                    if ctx.rd8(at.wrapping_add(1)) & 0x80 != 0 { (ctx.rd16(at) as u32 & 0x7fe0) >> 5 } else { 0xffff };
                crate::units::orders::start_attack(ctx, unit as u16, 3, target as u16);
            } else {
                let to_tile = ctx.rd16(o.wrapping_add(0xc));
                crate::units::orders::send_to(ctx, unit as u16, to_tile);
            }
        }
        let zone = ctx.rd32(sq.wrapping_add(0xc));
        crate::ai::control::reset_zone_task(ctx, 4, zone, 1);
        return 1;
    }
    let n = MONSTER_QUEUE_COUNT.get(ctx) as i32;
    if n >= QUEUE_CAP {
        return 0;
    }
    let timer = if kind == 0x31 {
        0x1c2
    } else {
        let task = crate::ai::tasks::add(ctx, 4, kind as i32, squad, tile as u32, extra as u32, 0, 0, 0);
        task as u8 as u32
    };
    let n = MONSTER_QUEUE_COUNT.get(ctx);
    let o = order(n);
    ctx.wr32(o, ctx.rd16(sq.wrapping_add(0x12)) as u32);
    ctx.wr32(o.wrapping_add(4), squad);
    ctx.wr32(o.wrapping_add(8), timer);
    ctx.wr16(o.wrapping_add(0xc), tile);
    MONSTER_QUEUE_COUNT.set(ctx, n.wrapping_add(1));
    ctx.wr16(o.wrapping_add(0xe), kind as u16);
    1
}
