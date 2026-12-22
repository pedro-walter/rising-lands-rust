//! Loading and saving the AI's and the map script's tables (P3-038): monster wave timers, the
//! zone tables, the task pool, the squads and the per-clan state. Roles of the tables read and
//! skipped as a whole are *unverified*.

use crate::crt::{stdio, string};
use crate::layout::ai::{self, CLAN_STATE_TAIL, SQUAD_HEADS, SQUAD_NEXT_FREE, TASK_LISTS};
use crate::layout::objectives::{ZONE_B_COUNTER, Zone, ZoneB};
use crate::layout::players::ClanState;
use crate::layout::waves::{WAVE_TIMER_COUNT, WaveTimer};
use crate::memory::{alloc_block_locked, free_locked_inline};
use crate::port::{Ctx, Mem, Regs, port};
use crate::rules::Fix;
use crate::savefile::{read, write};

const TASKS: u32 = ai::Task::BASE;
/// The list header of the free tasks: before the five headers at [`TASK_LISTS`].
const TASKS_HEADER: u32 = ai::TASKS_HEADER.addr;
const TASKS_HEADER_BYTES: u32 = 0x70;
const TASK_BYTES: u32 = 0x2580;
const SQUADS: u32 = ai::Squad::BASE;
const SQUADS_BYTES: u32 = 0xc80;
const SQUAD_HEADS_BYTES: u32 = 0x1e0;

const WAVE_TIMERS: u32 = WaveTimer::BASE;
const MONSTER_TIMER_COUNT: u32 = WAVE_TIMER_COUNT.addr;
const MONSTER_LEVEL_BYTE: u32 = 0x50a9ca;

/// A table of records that the map script keeps: a count word, then that many records.
const TABLE_COUNT: u32 = ai::SITE_COUNT.addr;
/// The record's word (2 bytes each, from [`TABLE_COUNT`] + 2).
const TABLE_WORDS: u32 = ai::SITE_TILES.addr;
/// The record's dword.
const TABLE_DWORDS: u32 = ai::SITE_MASKS.addr;
/// The record's byte (written at +1 by [`load_table_v1`]).
const TABLE_BYTES: u32 = ai::SITE_OCCUPANTS.addr;

/// The zone table ([`crate::layout::objectives::Zone`]: 400 records of 10 bytes) and the 100 of the
/// second table behind it.
const ZONES: u32 = Zone::BASE;
const ZONES_B: u32 = ZoneB::BASE;
const ZONES_B_COUNTER: u32 = ZONE_B_COUNTER.addr;

/// Four rows of 100 words, 200 bytes a row.
const WORD_ROWS: u32 = ai::WORD_ROWS.addr;

/// The AI script's nodes (`0x14` bytes each, up to 0x4b0) and the table of command words behind
/// them.
const SCRIPT_NODES: u32 = ai::ScriptNode::BASE;
const SCRIPT_ENTRY: u32 = ai::SCRIPT_ENTRIES.addr;
/// The count of nodes left once the first four are skipped.
const SCRIPT_NODE_COUNT: u32 = ai::SCRIPT_NODE_COUNT.addr;
/// The table of (name, value) pairs a node's name is looked up in, ended by a null name.
const SCRIPT_NAMES: u32 = ai::SCRIPT_NAMES.addr;

/// Guest `0x47e437`: loads the AI script file `path`: a 16-byte header (tag `RULE`, the size of
/// the string block at +8, the node count at +0xc and the entry count at +0xe), the nodes, the
/// entry words and the string block. With `resolve` equal to 1 each node whose top bit is set
/// has its name resolved by the guest routine `0x48d6fe`; otherwise it is looked up in the table
/// at [`SCRIPT_NAMES`]. A name that is the placeholder is cleared. Returns 0, or an error code:
/// `0x1a1a0001` bad sizes, `2` unknown name, `3` no memory, `4` cannot open or bad tag, `8` too
/// many nodes.
#[port(0x47e437, abi = "eax=path:u32, edx=resolve:u32 -> eax", check = 0xb3cb_c5b2, clobbers = "edx, eflags")]
pub fn load_script(ctx: &mut Ctx, path: u32, resolve: u32) -> u32 {
    // Five saved registers, 0x18 bytes of locals and the saved EDX: the header at +4.
    ctx.with_stack(0x30, |ctx, base| {
        let f = stdio::fopen_plain(ctx, path, 0x494f63);
        if f == 0 {
            return 0x1a1a_0004;
        }
        let head = base.wrapping_add(4);
        if stdio::fread(ctx, head, 1, 0x10, f) != 0x10 || ctx.rd32(head) != 0x454c_5552 {
            stdio::fclose(ctx, f);
            return 0x1a1a_0004;
        }
        let count = ctx.rd16(base.wrapping_add(0x10)) as u32;
        if count > 0x4b0 {
            stdio::fclose(ctx, f);
            return 0x1a1a_0008;
        }
        let n = stdio::fread(ctx, SCRIPT_NODES, 1, count * 0x14, f);
        if n != count * 0x14 {
            stdio::fclose(ctx, f);
            return 0x1a1a_0001;
        }
        let entries = ctx.rd16(base.wrapping_add(0x12)) as u32;
        if entries > 0x40 {
            stdio::fclose(ctx, f);
            return 0x1a1a_0001;
        }
        let n = stdio::fread(ctx, SCRIPT_ENTRY, 1, entries * 2, f);
        if n != entries * 2 {
            stdio::fclose(ctx, f);
            return 0x1a1a_0001;
        }
        let size = ctx.rd32(base.wrapping_add(0xc));
        let block = alloc_block_locked(ctx, size);
        ctx.wr32(base.wrapping_add(0x14), block);
        if block == 0 {
            stdio::fclose(ctx, f);
            return 0x1a1a_0003;
        }
        let n = stdio::fread(ctx, block, 1, size, f);
        if n != ctx.rd32(base.wrapping_add(0xc)) {
            stdio::fclose(ctx, f);
            free_locked_inline(ctx, block);
            return 0x1a1a_0001;
        }
        stdio::fclose(ctx, f);
        let nodes = count.wrapping_sub(4);
        ctx.wr32(SCRIPT_NODE_COUNT, nodes);
        let mut node = SCRIPT_NODES + 0x50;
        let mut i = 0i32;
        while i < nodes as i32 {
            if ctx.rd8(node + 3) & 0x80 != 0 {
                let name = (ctx.rd32(node) & 0x7fff_ffff).wrapping_add(block);
                let mut rc = 0;
                if string::strcmp(ctx, name, 0x494f4b) == 0 {
                    ctx.wr32(node, 0);
                } else if resolve == 1 {
                    let v = ctx.call(0x48d6fe, Regs { eax: name, ..Regs::default() }, &[]).eax;
                    ctx.wr32(node, v);
                    if v == 0 {
                        rc = 0x1a1a_0002;
                    }
                } else {
                    let mut entry = SCRIPT_NAMES;
                    rc = 0x1a1a_0002;
                    loop {
                        let key = ctx.rd32(entry);
                        if key == 0 {
                            break;
                        }
                        if string::strcmp(ctx, key, name) == 0 {
                            let v = ctx.rd32(entry + 4);
                            ctx.wr32(node, v);
                            rc = 0;
                            break;
                        }
                        entry = entry.wrapping_add(8);
                    }
                }
                if rc != 0 {
                    free_locked_inline(ctx, block);
                    return 0x1a1a_0002;
                }
            }
            node = node.wrapping_add(0x14);
            i += 1;
        }
        free_locked_inline(ctx, block);
        0
    })
}

/// Guest `0x47ac30`: loads the monster wave timers after [`super::waves::load_ini`]: the number
/// of timers, the size of a record, then each timer (its interval is scaled by 30, its
/// time cleared, and its level byte moved to the next level of its mask, in 16 steps, else 0xff).
/// Timers that are free (word 0xffff) are then dropped from the count, a used one moving into a
/// free slot below it. The original moves only its tile, so it goes on with the levels and the
/// interval of the free one; with fix C29 the whole timer moves.
#[port(0x47ac30, frame = 0x24, abi = "", check = 0x4ab0_a2b6, clobbers = "eax, eflags")]
pub fn load_monster_timers(ctx: &mut Ctx) {
    super::waves::load_ini(ctx);
    // 6 saved registers and 12 bytes of locals: the size word at +4.
    ctx.with_stack(0x24, |ctx, esp| {
        ctx.wr32(esp + 4, 0);
        read(ctx, MONSTER_TIMER_COUNT, 2);
        read(ctx, esp + 4, 2);
        let mut i = 0u32;
        while (ctx.rd16(MONSTER_TIMER_COUNT) as u32) > i {
            let (rec, size) = (WAVE_TIMERS + 12 * i, ctx.rd16(esp + 4) as u32);
            read(ctx, rec, size);
            let interval = ctx.rd16(rec + 4) as u32;
            ctx.wr16(rec + 4, (interval * 0x1e) as u16);
            let (mask, mut level) = (ctx.rd16(rec + 2) as u32, ctx.rd8(rec + 6));
            ctx.wr32(rec + 8, 0);
            let mut found = false;
            for _ in 0..16 {
                level = level.wrapping_add(1) & 0xf;
                if (1u32 << level) & mask != 0 {
                    found = true;
                    break;
                }
            }
            let level = if found { level } else { 0xff };
            ctx.wr8(MONSTER_LEVEL_BYTE + 12 * (i + 1), level);
            i += 1;
        }
        let mut i = ctx.rd16(MONSTER_TIMER_COUNT) as i32 - 1;
        while i >= 0 {
            let rec = WAVE_TIMERS + 12 * i as u32;
            if ctx.rd16(rec) == 0xffff {
                let count = ctx.rd16(MONSTER_TIMER_COUNT);
                ctx.wr16(MONSTER_TIMER_COUNT, count.wrapping_sub(1));
            } else {
                let mut found = false;
                let mut j = i - 1;
                while j >= 0 {
                    let to = WAVE_TIMERS + 12 * j as u32;
                    if ctx.rd16(to) == 0xffff {
                        let word = ctx.rd16(rec);
                        ctx.wr16(to, word);
                        if ctx.rules().has(Fix::C29) {
                            for off in (0..12).step_by(4) {
                                let v = ctx.rd32(rec + off);
                                ctx.wr32(to + off, v);
                            }
                        }
                        let count = ctx.rd16(MONSTER_TIMER_COUNT);
                        ctx.wr16(MONSTER_TIMER_COUNT, count.wrapping_sub(1));
                        found = true;
                        break;
                    }
                    j -= 1;
                }
                if !found {
                    return;
                }
            }
            i -= 1;
        }
    });
}

/// Reads the table at [`TABLE_COUNT`]: its count, then per record a word and a dword (and with
/// `bytes` a byte). Without `bytes` the byte of each record is set to 0xff first.
fn read_table(ctx: &mut Ctx, bytes: bool) {
    read(ctx, TABLE_COUNT, 2);
    if !bytes {
        for i in 0..ctx.rd16(TABLE_COUNT) as u32 {
            ctx.wr8(TABLE_BYTES + i, 0xff);
        }
    }
    let mut i = 0u32;
    while i < ctx.rd16(TABLE_COUNT) as u32 {
        read(ctx, TABLE_WORDS + 2 * i, 2);
        read(ctx, TABLE_DWORDS + 4 * i, 4);
        if bytes {
            read(ctx, TABLE_BYTES + i, 1);
        }
        i += 1;
    }
}

/// Guest `0x47bcc7`: reads the record table of a save of the older format: the count, each
/// record's word and dword; the record bytes are set to 0xff.
#[port(0x47bcc7, frame = 0x10, abi = "", check = 0xef76_a015, clobbers = "eax, eflags")]
pub fn load_table_v1(ctx: &mut Ctx) {
    read_table(ctx, false);
}

/// Guest `0x47bd40`: reads the record table of the current format (the count, then each
/// record's word, dword and byte).
#[port(0x47bd40, frame = 0x14, abi = "", check = 0x5dea_8fa6, clobbers = "eax, eflags")]
pub fn load_table(ctx: &mut Ctx) {
    read_table(ctx, true);
}

/// Guest `0x47bdb5`: writes the record table as [`load_table`] reads it.
#[port(0x47bdb5, frame = 0x14, abi = "", check = 0x5dea_8fa6, clobbers = "eax, eflags")]
pub fn save_table(ctx: &mut Ctx) {
    write(ctx, TABLE_COUNT, 2);
    let mut i = 0u32;
    while i < ctx.rd16(TABLE_COUNT) as u32 {
        write(ctx, TABLE_WORDS + 2 * i, 2);
        write(ctx, TABLE_DWORDS + 4 * i, 4);
        write(ctx, TABLE_BYTES + i, 1);
        i += 1;
    }
}

/// Reads a record count word, a record size word and that many records of the 10-byte table at
/// `table`.
fn read_records(ctx: &mut Ctx, table: u32, esp: u32) {
    // The count goes to +4 and the size to +0 of the frame.
    read(ctx, esp + 4, 2);
    read(ctx, esp, 2);
    let mut i = 0u16;
    while i < ctx.rd16(esp + 4) {
        let size = ctx.rd16(esp) as u32;
        read(ctx, table + i as u32 * 10, size);
        i = i.wrapping_add(1);
    }
}

/// Guest `0x47c04a`: reads the zone table: the first four words of every record are set to 0xffff,
/// then come a record count, a record size and the records.
#[port(0x47c04a, abi = "", check = 0x7690_3d70, clobbers = "eax, eflags")]
pub fn load_zones(ctx: &mut Ctx) {
    ctx.with_stack(0x10, |ctx, esp| {
        for i in 0..0x190u32 {
            for w in 0..4 {
                ctx.wr16(ZONES + 10 * i + 2 * w, 0xffff);
            }
        }
        read_records(ctx, ZONES, esp);
    });
}

/// Guest `0x47c0c3`: writes the zone table: the count 0x190, the record size 10 and the records.
#[port(0x47c0c3, abi = "", check = 0xd2bf_8a42, clobbers = "eax, eflags")]
pub fn save_zones(ctx: &mut Ctx) {
    ctx.with_stack(0x10, |ctx, esp| {
        ctx.wr32(esp, 0x190);
        ctx.wr32(esp + 4, 10);
        write(ctx, esp, 2);
        write(ctx, esp + 4, 2);
        let mut i = 0u16;
        while i < ctx.rd16(esp) {
            let size = ctx.rd16(esp + 4) as u32;
            write(ctx, ZONES + i as u32 * 10, size);
            i = i.wrapping_add(1);
        }
    });
}

/// Guest `0x47c24d`: reads the second zone table (100 records of 10 bytes): each record is first
/// set to type 200 with the other fields 0xff and 0 ([`ZONES_B`]) and the dword behind the table
/// cleared, then come a count, a size and the records.
#[port(0x47c24d, abi = "", check = 0x5b55_3001, clobbers = "eax, eflags")]
pub fn load_zones_b(ctx: &mut Ctx) {
    ctx.with_stack(0x14, |ctx, esp| {
        ctx.wr32(esp + 4, 0);
        ctx.wr32(esp, 0);
        ctx.wr32(ZONES_B_COUNTER, 0);
        for i in 0..100u32 {
            let r = ZONES_B + 10 * i;
            ctx.wr8(r, 0xc8);
            ctx.wr8(r + 1, 0xff);
            ctx.wr16(r + 2, 0xffff);
            ctx.wr8(r + 4, 0xff);
            ctx.wr8(r + 5, 0xff);
            ctx.wr16(r + 6, 0xffff);
            ctx.wr8(r + 8, 0);
        }
        read_records(ctx, ZONES_B, esp);
    });
}

/// Guest `0x47c30f`: skips 16 bytes of the save file (one byte at a time, four times four).
#[port(0x47c30f, abi = "", check = 0xda15_97b9, clobbers = "eax, eflags")]
pub fn skip_16(ctx: &mut Ctx) {
    ctx.with_stack(0xc, |ctx, esp| {
        for _ in 0..16 {
            read(ctx, esp, 1);
        }
    });
}

/// Guest `0x47c404`: reads four rows of 100 word and byte pairs: the rows of words at
/// [`WORD_ROWS`] are first set to 0xffff; each word is stored, each byte goes to a scratch buffer
/// (the bytes are not kept).
#[port(0x47c404, abi = "", check = 0x46ac_1f3c, clobbers = "eax, eflags")]
pub fn load_word_rows(ctx: &mut Ctx) {
    for row in 0..4u32 {
        for i in 0..100u32 {
            ctx.wr16(WORD_ROWS + row * 200 + i * 2, 0xffff);
        }
    }
    // 6 saved registers and 0x324 bytes of locals: 800 bytes of scratch bytes, then a counter.
    ctx.with_stack(0x18 + 0x324, |ctx, esp| {
        for row in 0..4u32 {
            for i in 0..100u32 {
                read(ctx, WORD_ROWS + row * 200 + i * 2, 2);
                read(ctx, esp + row * 200 + i * 2, 1);
            }
        }
    });
}

/// Guest `0x47d1b8`: reads the task list headers (0x70 bytes) and the task pool, then points the
/// base of each of the five list headers at the pool.
#[port(0x47d1b8, frame = 0x8, abi = "", check = 0x9d5e_0e82, clobbers = "eax, eflags")]
pub fn load_tasks(ctx: &mut Ctx) {
    read(ctx, TASKS_HEADER, TASKS_HEADER_BYTES);
    read(ctx, TASKS, TASK_BYTES);
    ctx.wr32(TASKS_HEADER + 0xc, TASKS);
    for k in 0..5 {
        ctx.wr32(TASK_LISTS + 0x10 * k + 0xc, TASKS);
    }
}

/// Guest `0x47d1fd`: writes the task list headers and the task pool.
#[port(0x47d1fd, frame = 0x4, abi = "", check = 0x0e1c_f9ed, clobbers = "eax, eflags")]
pub fn save_tasks(ctx: &mut Ctx) {
    write(ctx, TASKS_HEADER, TASKS_HEADER_BYTES);
    write(ctx, TASKS, TASK_BYTES);
}

/// Guest `0x48133a`: reads the 20 bytes after the clan state.
#[port(0x48133a, frame = 0x4, abi = "", check = 0xaba2_2ead, clobbers = "eax, eflags")]
pub fn load_clan_state_tail(ctx: &mut Ctx) {
    read(ctx, CLAN_STATE_TAIL.addr, 0x14);
}

/// Guest `0x481328`: writes the 20 bytes after the clan state.
#[port(0x481328, frame = 0x4, abi = "", check = 0xaba2_2ead, clobbers = "eax, eflags")]
pub fn save_clan_state_tail(ctx: &mut Ctx) {
    write(ctx, CLAN_STATE_TAIL.addr, 0x14);
}

/// Guest `0x4826a7`: reads the squads, the next free squad and the squad heads.
#[port(0x4826a7, frame = 0x4, abi = "", check = 0x25fa_6b69, clobbers = "eax, eflags")]
pub fn load_squads(ctx: &mut Ctx) {
    read(ctx, SQUADS, SQUADS_BYTES);
    read(ctx, SQUAD_NEXT_FREE.addr, 4);
    read(ctx, SQUAD_HEADS.addr, SQUAD_HEADS_BYTES);
}

/// Guest `0x4826d9`: writes the squads, the next free squad and the squad heads.
#[port(0x4826d9, frame = 0x4, abi = "", check = 0x25fa_6b69, clobbers = "eax, eflags")]
pub fn save_squads(ctx: &mut Ctx) {
    write(ctx, SQUADS, SQUADS_BYTES);
    write(ctx, SQUAD_NEXT_FREE.addr, 4);
    write(ctx, SQUAD_HEADS.addr, SQUAD_HEADS_BYTES);
}

/// Where the four clans' state ([`ClanState`], 0x40 bytes) is.
const CLAN_STATE: u32 = ClanState::BASE;

/// Guest `0x47fb6c`: loads the AI's part of a saved game: the clan state, the tasks, the squads,
/// the AI clan records (both parts and the third), the monster waves, the script table, the tail
/// of the clan state and the trade state, in that order.
#[port(0x47fb6c, abi = "", check = 0xdd0e_1539, clobbers = "eax, eflags")]
pub fn load_ai_state(ctx: &mut Ctx) {
    // One saved register and the return address of the calls.
    ctx.with_stack(0x4, |ctx, _| {
        read(ctx, CLAN_STATE, 0x40);
        load_tasks(ctx);
        load_squads(ctx);
        crate::ai::load_clans_tail(ctx);
        crate::ai::load_clans(ctx);
        crate::ai::load_clan_c(ctx);
        super::waves::load_save(ctx);
        load_table(ctx);
        load_clan_state_tail(ctx);
        crate::trade::load_state(ctx);
    });
}

/// Guest `0x47fbab`: writes the AI's part of a saved game, in the order [`load_ai_state`] reads
/// it: the clan state, the tasks, the squads, the AI clan records (both parts and the third),
/// the monster waves, the script table, the tail of the clan state and the trade state.
#[port(0x47fbab, abi = "", check = 0xdd0e_1539, clobbers = "eax, eflags")]
pub fn save_ai_state(ctx: &mut Ctx) {
    // One saved register and the return address of the calls.
    ctx.with_stack(0x4, |ctx, _| {
        write(ctx, CLAN_STATE, 0x40);
        save_tasks(ctx);
        save_squads(ctx);
        crate::ai::profile::save_clans_tail(ctx);
        crate::ai::save_clans(ctx);
        crate::ai::save_clan_c(ctx);
        super::waves::save(ctx);
        save_table(ctx);
        save_clan_state_tail(ctx);
        crate::trade::save_state(ctx);
    });
}
