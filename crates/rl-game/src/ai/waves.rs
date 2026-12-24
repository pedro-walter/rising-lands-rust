//! Monster waves: where a wave unit appears, and the end of a pending order. `docs/re/AI.md`.

use crate::layout::TICK_COUNTER;
use crate::layout::map::{MAP_HEIGHT, MAP_WIDTH, TILE_FLAGS_PTR};
use crate::layout::waves::*;
use crate::port::{Ctx, Mem, Regs, port};
use crate::rules::Fix;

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
///
/// So near the top of the map a unit may appear in row -1, which is the last of the 256, and at the
/// right edge in the column after the last. With fix C31 the same rings are searched in the same
/// order, but the side columns hold the rows between the two corners and only tiles of the
/// map count.
#[port(0x479f20, abi = "eax=tile:u32, edx=kind:u16 -> eax", check = 0x7eb1_bbec, clobbers = "eflags")]
pub fn find_spawn_tile(ctx: &mut Ctx, tile: u32, kind: u16) -> u32 {
    let x = (tile & 0xff) as i32;
    let y = ((tile & 0xffff) >> 8) as i32;
    let w = MAP_WIDTH.get(ctx) as i32;
    let h = MAP_HEIGHT.get(ctx) as i32;
    if w <= x || h <= y {
        return 0xffff;
    }
    if ctx.rules().has(Fix::C31) {
        return spawn_tile_on_map(ctx, (x, y), (w, h), kind);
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

/// [`find_spawn_tile`] with fix C31.
fn spawn_tile_on_map(ctx: &Ctx, (x, y): (i32, i32), (w, h): (i32, i32), kind: u16) -> u32 {
    (1..0x1e_i32)
        .flat_map(|r| {
            let rows = [y - r, y + r].into_iter().flat_map(move |at| (x - r..=x + r).map(move |c| (c, at)));
            let columns = [x - r, x + r].into_iter().flat_map(move |at| (y - r + 1..y + r).map(move |c| (at, c)));
            rows.chain(columns)
        })
        .filter(|&(x, y)| (0..w).contains(&x) && (0..h).contains(&y))
        .map(|(x, y)| (y << 8 | x) as u32)
        .find(|&tile| spawn_open(ctx, kind, tile))
        .unwrap_or(0xffff)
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
const TIMERS: u32 = WaveTimer::BASE;
/// The flag byte, a count word and three dwords the monster INI sets (`0x50a9bc`..`0x50a9c8`).
const INI_FLAG: u32 = HUMAN_ONLY.addr;
const INI_VALUES: u32 = TARGET_CHANCES.addr;
/// A byte cleared when the squad is formed (`0x47af90`) and loaded with the save.
const WAVE_BYTE: u32 = WAVES_STARTED.addr;
/// The word after it: the number of wave timers kept in a save.
const TIMER_COUNT: u32 = WAVE_TIMER_COUNT.addr;
/// Unit counts per wave level and unit type (`0x50af84`, 26 per level, 16 levels).
const UNITS: u32 = WAVE_UNITS.addr;
/// A byte per wave level: how many units of the level were counted (`0x50b124`).
const LEVEL_COUNTS: u32 = WAVE_SIZES.addr;
/// The two dwords set when the squad is formed.
const SQUAD_STATE: [u32; 2] = [MONSTERS_GATHERED.at(0), MONSTERS_GATHERED.at(1)];

/// The four monster INI values: (the file, the section, the key, the default) addresses. The
/// first is a flag, the others are stored as dwords at [`INI_VALUES`].
pub(super) const INI_PARAMS: [(u32, u32, u32, u32); 4] = [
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
#[port(0x47a601, frame = 0x134, abi = "", check = 0x46ac_1f3c, clobbers = "eax, eflags")]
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
/// saved number of timers is moved by the ticks that passed since the save. Fix F05
/// (`docs/FIXES.md`, both profiles): the unit counts and [`LEVEL_COUNTS`] are then made again from
/// `MONSTRE.INI` ([`rebuild_units`]), as saves of the original may hold a table the queue
/// overflow (F04) wrote over. The file has the count of the orders but only the first four of them;
/// the others are what the memory held before, except with fix C36 ([`restore_orders`]).
#[port(0x47b796, abi = "", check = 0x9a12_9bba, clobbers = "eax, eflags")]
pub fn load_save(ctx: &mut Ctx) {
    read_ini_params(ctx);
    // Three saved registers and four bytes of locals: the tick counter of the save.
    ctx.with_stack(0x10, |ctx, saved| {
        for (buf, n) in save_blocks(saved) {
            crate::savefile::read(ctx, buf, n);
        }
        rebuild_units(ctx);
        if ctx.rules().has(Fix::C36) {
            restore_orders(ctx);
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

/// Fix C40 goes off after a load (P6-59). With it the order total grew far past what the original reaches, and
/// the original would send no wave until it fell under 50, perhaps never. It becomes what the original will take off
/// it again: the units of each order and of the squads on the lost list. A timer that waited with C40 begins its
/// interval now; else all of them would send their waves in one tick.
pub fn leave_c40(ctx: &mut Ctx) {
    use crate::layout::ai::Squad;
    let orders = (0..MONSTER_QUEUE_COUNT.get(ctx)).map(|i| MonsterOrder::at(i).counter(ctx));
    let lost = (0..u32::from(MONSTER_LOST_COUNT.get(ctx))).map(|i| MONSTER_LOST.get(ctx, i));
    let lost = lost.filter(|&s| s < Squad::COUNT).map(|s| u32::from(Squad::at(s).units(ctx)));
    let total = orders.chain(lost).fold(0, u32::wrapping_add);
    MONSTER_ORDER_TOTAL.set(ctx, total);
    let now = TICK_COUNTER.get(ctx);
    for t in (0..u32::from(WAVE_TIMER_COUNT.get(ctx))).map(WaveTimer::at) {
        let (interval, age) = (i32::from(t.interval(ctx)), now.wrapping_sub(t.last(ctx)) as i32);
        if interval != 0 && age >= interval {
            t.set_last(ctx, now);
        }
    }
}

/// How many orders a saved game holds.
const SAVED_ORDERS: u32 = 4;

/// Fix C36, after a load (the tasks and squads are read before the waves): the orders past the
/// fourth are dropped and made again from the tasks that carry them out ([`queue_order`]). A squad
/// that is left without an order (a march has no task, so its tile is lost) goes on the lost
/// list, where it gets a new target.
fn restore_orders(ctx: &mut Ctx) {
    use crate::ai::squads;
    use crate::layout::ai::{ListHeader, Squad, TASK_LISTS, Task};
    if MONSTER_QUEUE_COUNT.get(ctx) <= SAVED_ORDERS {
        return;
    }
    MONSTER_QUEUE_COUNT.set(ctx, SAVED_ORDERS);
    let has_order = |ctx: &Ctx, squad: u32| {
        (0..MONSTER_QUEUE_COUNT.get(ctx)).any(|i| MonsterOrder::at(i).entry(ctx) == squad)
            || (0..MONSTER_LOST_COUNT.get(ctx) as u32).any(|i| MONSTER_LOST.get(ctx, i) == squad)
    };
    // No list is longer than the 100 records there are, whatever the file says.
    let list = |head: i32, next: &dyn Fn(u32) -> i32| -> Vec<u32> {
        std::iter::successors(Some(head), |&i| Some(next(i as u32)))
            .take_while(|&i| i != -1)
            .take(100)
            .map(|i| i as u32)
            .collect()
    };
    let tasks = list(ListHeader::from_addr(TASK_LISTS + 4 * 0x10).head(ctx), &|i| Task::at(i).next(ctx));
    for task in tasks {
        let t = Task::at(task);
        let (squad, kind, count) = (t.keys(ctx, 0), t.kind(ctx), MONSTER_QUEUE_COUNT.get(ctx));
        let queued = (0x2e..=0x30).contains(&kind) && squad < Squad::COUNT && !has_order(ctx, squad);
        if queued && count < QUEUE_CAP as u32 {
            let o = MonsterOrder::at(count);
            o.set_counter(ctx, Squad::at(squad).units(ctx) as u32);
            o.set_entry(ctx, squad);
            o.set_timer(ctx, task);
            o.set_tile(ctx, t.keys(ctx, 1) as u16);
            o.set_command(ctx, kind);
            MONSTER_QUEUE_COUNT.set(ctx, count + 1);
        }
    }
    let pack = list(squads::head_inline(ctx, 4, 0x10), &|i| Squad::at(i).next(ctx));
    for squad in pack {
        if !has_order(ctx, squad) && MONSTER_LOST_COUNT.get(ctx) < 0x10 {
            push_lost(ctx, squad);
        }
    }
}

/// Fix F05 (`docs/FIXES.md`): the unit counts ([`UNITS`], 16 levels of 26 unit types) and
/// [`LEVEL_COUNTS`] from the lines `GROUPE00` .. `GROUPE15` of `[GENERAL]` in `MONSTRE.INI`: each
/// comma separated number is a group value, turned into a unit type through
/// [`MONSTER_GROUP_KINDS`] (types of 26 and above are left out). A missing line leaves its level
/// empty; a host without game files (the difftest) leaves both tables as they are.
pub fn rebuild_units(ctx: &mut Ctx) {
    let mut lines = Vec::with_capacity(16);
    for level in 0..16 {
        let key = format!("GROUPE{level:02}");
        let Some(line) = ctx.host().win32.fix_profile_value(".\\monstre.ini", "GENERAL", &key) else {
            return;
        };
        lines.push(line);
    }
    let mut units = [0u8; 16 * 26];
    let mut sizes = [0u8; 16];
    for (level, line) in lines.iter().enumerate() {
        let Some(line) = line else { continue };
        for value in line.split(',').filter_map(|t| t.trim().parse::<u8>().ok()) {
            let kind = ctx.rd8(MONSTER_GROUP_KINDS.addr.wrapping_add(value as u32)) as usize;
            if kind < 26 {
                units[level * 26 + kind] = units[level * 26 + kind].wrapping_add(1);
                sizes[level] = sizes[level].wrapping_add(1);
            }
        }
    }
    ctx.wr_bytes(UNITS, &units);
    ctx.wr_bytes(LEVEL_COUNTS, &sizes);
}

/// Guest `0x47b8e8`: writes the monster state to the open file, in the order [`load_save`]
/// reads it.
#[port(0x47b8e8, frame = 0x4, abi = "", check = 0x60b1_e32d, clobbers = "eax, eflags")]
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
#[port(0x47af90, frame = 0x48, abi = "", check = 0x4ab0_a2b6, clobbers = "eax, eflags")]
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

/// The number of monsters from which on no new wave comes.
const WAVE_LIMIT: u32 = 0x32;

/// Whether there are too many monsters for a new wave. The original asks [`MONSTER_ORDER_TOTAL`],
/// which keeps many of the dead: it falls only when an order ends with its squad dead, by the squad's
/// size when the order was made. Fix C40 counts the living ([`living_monsters`]) at each question and
/// leaves the total to the original's bookkeeping, so a saved game needs no change either way.
/// ([`form_squads`] asks the total under every profile: it has just counted the map's monsters, all alive.)
fn too_many_monsters(ctx: &Ctx) -> bool {
    if ctx.rules().has(Fix::C40) {
        living_monsters(ctx) >= WAVE_LIMIT
    } else {
        MONSTER_ORDER_TOTAL.get(ctx) as i32 >= WAVE_LIMIT as i32
    }
}

/// The units of clan 4 that are neither gone (state 0) nor dying (state 4), wherever they are (one
/// inside a vehicle too), but for the vehicles (types 0xb to 0x11), which are no monsters: a wave
/// has none, and one that monsters have taken was never counted.
fn living_monsters(ctx: &Ctx) -> u32 {
    use crate::layout::units::unit;
    let monster = |slot: &u32| {
        let u = unit(ctx, *slot);
        u.owner(ctx) == 4 && !matches!(u.state(ctx), 0 | 4) && !matches!(u.kind(ctx), 0xb..=0x11)
    };
    (0..0x320).filter(monster).count() as u32
}

/// Guest `0x47a81d`: a wave of `level` (0xff: none) appears around `tile` (low word), when the
/// order total is under 0x32 (with fix C40: the living monsters, [`too_many_monsters`]) and the lost list under 0x10 and a squad of clan 4 (kind 0x10) can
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
        if level == 0xff || too_many_monsters(ctx) || MONSTER_LOST_COUNT.get(ctx) >= 0x10 {
            return;
        }
        let squad = squads::alloc(ctx, 4, 0x10);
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
                let at = find_spawn_tile(ctx, tile & 0xffff, kind as u16) & 0xffff;
                if at == 0xffff {
                    continue;
                }
                let slot = crate::units::init::spawn(ctx, at, 1, kind as u8, 4) & 0xffff;
                if slot == 0xffff {
                    continue;
                }
                let slot = slot as u16;
                MONSTER_ORDER_TOTAL.set(ctx, MONSTER_ORDER_TOTAL.get(ctx).wrapping_add(1));
                crate::units::ops::set_owner(ctx, slot, 4);
                crate::units::lifecycle::place_on_map(ctx, slot);
                let rec = UNITS_PTR.get(ctx).wrapping_add(slot as u32 * 0x114);
                let effect = if crate::rng::rand(ctx) & 1 == 0 { 0x20 } else { 0x1f };
                let at = ctx.rd16(rec + 8);
                crate::projectiles::spawn_pushed(ctx, effect, at, at, 0, [0; 5]);
                squads::add_unit(ctx, squad, slot);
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
    frame = 0x1c,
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

/// The cursor over the wave timers that [`tick`] moves on when it looks for a tile without an
/// interval (`0x5223d4`).
const TIMER_CURSOR: u32 = AMBUSH_CURSOR.addr;
/// What a lost squad's march timer restarts at.
const MARCH_TIMER: u32 = 0x1c2;
/// Tries left for each kind of target of a lost squad.
const TRIES: u32 = 0x14;

/// One timer of [`TIMERS`]: its tile (+0), level mask (+2), interval (+4), current level (+6)
/// and last time (+8).
fn timer(i: u32) -> u32 {
    TIMERS.wrapping_add(i.wrapping_mul(12))
}

/// The next level in `mask` after `level` (levels 0..15, wrapping), 0xff when the mask is empty.
fn next_level(level: u8, mask: u16) -> u8 {
    let mut l = level;
    for _ in 0..0x10 {
        l = l.wrapping_add(1) & 0xf;
        if (1u32 << l) as u16 & mask != 0 {
            return l;
        }
    }
    0xff
}

/// Guest `0x47b283`: the monster waves of a tick. On the first call every wave timer starts at
/// the current tick ([`WAVE_BYTE`] set). In mission 0x17 the last lost squad (see
/// [`MONSTER_LOST`]) is only handed to a task (kind 0x12) and dropped when the task is made.
/// Otherwise: each timer with an interval whose time is up moves to the next level of its mask
/// and spawns a wave there ([`spawn_wave`]); each march order (kind 0x31) counts down and, at 0,
/// restarts at 0x1c2 and sends its squad's units to its tile, or is ended and its squad freed
/// when the squad is empty. Then the last lost squad picks a target clan (1-3 or 0 by the RNG,
/// never one a human plays when [`INI_FLAG`] is set) and a draw below 100 against the three INI
/// values, and tries up to 20 tiles of each kind in turn that share the occupant of its first
/// unit's tile: a monster (type 0x18) first tries tiles of class 0x1c (order 0x31), then by the
/// draw tiles of timers without an interval (0x2e), buildings of the clan (0x30; the list owner
/// when the draw is below the first value) and tiles of class 0x1c (0x2f). The squad leaves the
/// lost list when an order is filed or it has no unit.
#[port(0x47b283, frame = 0x5c, abi = "", check = 0x1f99_ed1f, clobbers = "eax, eflags")]
pub fn tick(ctx: &mut Ctx) {
    // The frame: 6 saved registers and 0x44 bytes of locals ([`Frame`]), kept in guest memory as
    // the original leaves them: a later callee of the game loop reads them as stale words.
    ctx.with_stack(0x5c, |ctx, base| {
        let f = Frame(base);
        if ctx.rd8(WAVE_BYTE) == 0 {
            ctx.wr8(WAVE_BYTE, 1);
            let mut i = 0u32;
            while (i as i32) < ctx.rd16(TIMER_COUNT) as i32 {
                let t = TICK_COUNTER.get(ctx);
                ctx.wr32(timer(i) + 8, t);
                i += 1;
            }
        }
        if crate::campaign::mission(ctx).0 == 0x17 {
            let n = MONSTER_LOST_COUNT.get(ctx);
            if n != 0 {
                let squad = MONSTER_LOST.get(ctx, n as u32 - 1);
                if crate::ai::tasks::add(ctx, 4, 0x12, squad, 0, 0, 0, 0, 0) != -1 {
                    drop_lost(ctx);
                }
            }
            return;
        }
        spawn_due(ctx, f);
        march(ctx, f);
        if MONSTER_LOST_COUNT.get(ctx) != 0 && retarget_lost(ctx, f) {
            drop_lost(ctx);
        }
    });
}

/// The locals of [`tick`] at their offsets in its frame (from the lowest address).
#[derive(Clone, Copy)]
struct Frame(u32);

impl Frame {
    /// The order handed to [`end_order`]: an end kind and the entry.
    const ORDER: u32 = 0;
    const DRAW: u32 = 0x24;
    const NOW: u32 = 0x28;
    const TRIES_BUILDING: u32 = 0x2c;
    const TIMERS_LEFT: u32 = 0x30;
    const TRIES_MONSTER: u32 = 0x34;
    const TRIES_LAST: u32 = 0x38;
    const TRIES_TIMER: u32 = 0x3c;
    const CLAN: u32 = 0x40;

    fn at(self, off: u32) -> u32 {
        self.0 + off
    }
}

/// Takes the last squad off the lost list.
fn drop_lost(ctx: &mut Ctx) {
    let n = MONSTER_LOST_COUNT.get(ctx);
    MONSTER_LOST_COUNT.set(ctx, n.wrapping_sub(1));
}

/// Game ticks per second at normal speed (F01, `docs/FIXES.md`); the original too takes the seconds of a
/// timer in the map file times 30 ([`crate::ai::saveload::load_monster_timers`]).
const TICKS_PER_SECOND: u32 = 30;

/// The least time from one wave to the next with fix C40, in ticks: two minutes, and up to one more
/// as the living monsters come near the limit.
fn wave_pause(living: u32) -> u32 {
    120 * TICKS_PER_SECOND + 60 * TICKS_PER_SECOND * living / WAVE_LIMIT
}

/// Fix C40, only while the original's own count would let no wave come any more: whether timer `i`,
/// whose time is up at `now`, has to wait. The waves then come one at a time, [`wave_pause`] apart,
/// from the timer that is late the longest; one that waits (also for the living to be fewer) keeps its
/// time and level, so the newest time of all timers is that of the last wave, and nothing more has to
/// be stored or saved: [`load_save`] moves those times with the clock.
fn has_to_wait(ctx: &Ctx, i: u32, now: u32) -> bool {
    if !ctx.rules().has(Fix::C40) || (MONSTER_ORDER_TOTAL.get(ctx) as i32) < WAVE_LIMIT as i32 {
        return false;
    }
    let living = living_monsters(ctx);
    if living >= WAVE_LIMIT || MONSTER_LOST_COUNT.get(ctx) >= 0x10 {
        return true;
    }
    let since = |t: &WaveTimer| now.wrapping_sub(t.last(ctx)) as i32;
    let senders = || {
        let all = (0..WAVE_TIMER_COUNT.get(ctx) as u32).map(|i| (i, WaveTimer::at(i)));
        all.filter(|(_, t)| t.interval(ctx) != 0 && t.levels(ctx) != 0)
    };
    let last_wave = senders().map(|(_, t)| since(&t)).min();
    // The first of those equally late, as in the order of the table.
    let next = senders().min_by_key(|(_, t)| t.interval(ctx) as i32 - since(t)).map(|(i, _)| i);
    last_wave.is_some_and(|ticks| ticks < wave_pause(living) as i32) || next != Some(i)
}

/// The timers with an interval whose time is up: next level, time reset, wave spawned. With fix C40
/// a timer may have to wait for its turn ([`has_to_wait`]).
fn spawn_due(ctx: &mut Ctx, f: Frame) {
    let now = TICK_COUNTER.get(ctx);
    ctx.wr32(f.at(Frame::NOW), now);
    let n = ctx.rd16(TIMER_COUNT) as u32;
    ctx.wr32(f.at(Frame::TIMERS_LEFT), n);
    for i in 0..n {
        let t = timer(i);
        let interval = ctx.rd16(t + 4) as i32;
        if interval == 0 || (now.wrapping_sub(ctx.rd32(t + 8)) as i32) < interval || has_to_wait(ctx, i, now) {
            continue;
        }
        let level = next_level(ctx.rd8(t + 6), ctx.rd16(t + 2));
        ctx.wr8(t + 6, level);
        ctx.wr32(t + 8, now);
        let (tile, level) = (ctx.rd16(t) as u32, ctx.rd8(t + 6));
        spawn_wave(ctx, tile, level);
    }
    if n != 0 {
        ctx.wr32(f.at(Frame::TIMERS_LEFT), 0);
    }
}

/// The march orders (kind 0x31) of the queue.
fn march(ctx: &mut Ctx, f: Frame) {
    use crate::ai::squads;
    let order = f.at(Frame::ORDER);
    let mut i = 0u32;
    while (i as i32) < MONSTER_QUEUE_COUNT.get(ctx) as i32 {
        let o = MonsterOrder::at(i).addr;
        if ctx.rd16(o + 0xe) != 0x31 {
            i = i.wrapping_add(1);
            continue;
        }
        let timer = ctx.rd32(o + 8).wrapping_sub(1);
        ctx.wr32(o + 8, timer);
        if timer as i32 > 0 {
            i = i.wrapping_add(1);
            continue;
        }
        let entry = ctx.rd32(o + 4);
        ctx.wr32(o + 8, MARCH_TIMER);
        let mut unit = squads::first_unit(ctx, entry) & 0xffff;
        if unit == 0xffff {
            ctx.wr32(order, 0);
            let entry = ctx.rd32(o + 4);
            ctx.wr32(order + 4, entry);
            end_order(ctx, order);
            let entry = ctx.rd32(order + 4);
            // The last order took this one's place: look at the same index again.
            i = i.wrapping_sub(1);
            squads::free(ctx, 4, entry as i32);
        }
        let o = MonsterOrder::at(i).addr;
        while unit != 0xffff {
            let tile = ctx.rd16(o + 0xc);
            crate::units::orders::send_to(ctx, unit as u16, tile);
            unit = squads::next_unit(ctx) & 0xffff;
        }
        i = i.wrapping_add(1);
    }
}

/// Up to [`TRIES`] tiles from `pick` (0xffff ends the tries) that share the occupant of `from`;
/// files order `kind` for `squad` on the first one the queue takes. Whether one did. The count of
/// failed tries is kept at `count` in the frame.
fn try_tiles(
    ctx: &mut Ctx,
    count: u32,
    kind: u32,
    squad: u32,
    from: u16,
    mut pick: impl FnMut(&mut Ctx) -> u16,
) -> bool {
    ctx.wr32(count, 0);
    for k in 0..TRIES {
        let tile = pick(ctx);
        if tile == 0xffff {
            return false;
        }
        if crate::map::same_occupant(ctx, from as u32, tile as u32) & 0xff != 0
            && queue_order(ctx, kind, squad, tile, from) != 0
        {
            return true;
        }
        ctx.wr32(count, k + 1);
    }
    false
}

/// The next timer without an interval (and with a tile) after [`TIMER_CURSOR`], which moves on
/// to it; 0xffff after as many steps as there are timers.
fn next_still_timer(ctx: &mut Ctx) -> u16 {
    let mut k = 0i32;
    loop {
        let n = ctx.rd16(TIMER_COUNT) as i32;
        if k >= n {
            return 0xffff;
        }
        let c = ctx.rd32(TIMER_CURSOR).wrapping_add(1);
        ctx.wr32(TIMER_CURSOR, c);
        if n <= c as i32 {
            ctx.wr32(TIMER_CURSOR, 0);
        }
        let t = timer(ctx.rd32(TIMER_CURSOR));
        if ctx.rd16(t + 4) == 0 {
            let tile = ctx.rd16(t);
            if tile != 0xffff {
                return tile;
            }
        }
        k += 1;
    }
}

/// A new target for the last lost squad; whether it leaves the lost list (an order was filed,
/// or the squad is empty and freed).
fn retarget_lost(ctx: &mut Ctx, f: Frame) -> bool {
    use crate::ai::squads;
    use crate::map::tiles::random_class_1c_tile;
    let mut clan = loop {
        let c = (crate::rng::rand(ctx) & 3) + 1;
        let c = if c as i32 >= 4 { 0 } else { c };
        ctx.wr32(f.at(Frame::CLAN), c);
        if ctx.rd8(INI_FLAG) == 0 || crate::players::controller_reg(ctx, c & 0xff) & 0xff != 2 {
            break c;
        }
    };
    let n = MONSTER_LOST_COUNT.get(ctx);
    let squad = MONSTER_LOST.get(ctx, n as u32 - 1);
    let unit = squads::first_unit(ctx, squad) & 0xffff;
    if unit == 0xffff {
        squads::free(ctx, 4, squad as i32);
        return true;
    }
    let from = crate::units::records::tile_7c_reg(ctx, unit as u16) as u16;
    let draw = crate::rng::rand(ctx) % 100;
    ctx.wr32(f.at(Frame::DRAW), draw);
    let tile_1c = |ctx: &mut Ctx| random_class_1c_tile(ctx) as u16;
    if crate::units::kind(ctx, unit as u16).0 & 0xff == 0x18
        && try_tiles(ctx, f.at(Frame::TRIES_MONSTER), 0x31, squad, from, tile_1c)
    {
        return true;
    }
    let v0 = ctx.rd32(INI_VALUES);
    let pick = if (draw as i32) < v0 as i32 {
        clan = crate::layout::units::LIST_OWNER.get(ctx) as u32;
        ctx.wr32(f.at(Frame::CLAN), clan);
        0
    } else {
        let sum = v0.wrapping_add(ctx.rd32(INI_VALUES + 4));
        if sum as i32 > draw as i32 {
            1
        } else if sum.wrapping_add(ctx.rd32(INI_VALUES + 8)) as i32 > draw as i32 {
            2
        } else {
            3
        }
    };
    if pick == 2 && try_tiles(ctx, f.at(Frame::TRIES_TIMER), 0x2e, squad, from, next_still_timer) {
        return true;
    }
    if pick <= 2 {
        let building = |ctx: &mut Ctx| crate::ai::control::random_building_tile(ctx, clan as u8, 3) as u16;
        if try_tiles(ctx, f.at(Frame::TRIES_BUILDING), 0x30, squad, from, building) {
            return true;
        }
    }
    try_tiles(ctx, f.at(Frame::TRIES_LAST), 0x2f, squad, from, tile_1c)
}
