//! Whole saved games and map files: the readers and writers that walk every part of the game
//! state through the open file ([`crate::savefile`]), the slot name scan, and the objective text
//! and picture loader.

use crate::economy::stock;
use crate::layout::CAMPAIGN_MISSION;
use crate::layout::buildings::{BUILDING_TYPE_ENABLED, LOOP_FLAGS};
use crate::layout::map::{
    MAP_HEIGHT, MAP_WIDTH, MINIMAP_X, MINIMAP_Y, TERRAIN_IMAGE_VALUE, TILE_AUX_PTR, TILE_CLASS_PTR, TILE_FLAGS_PTR,
    TILE_IMAGE_FLAGS_PTR, TILE_IMAGES_PTR, VIEW_X, VIEW_Y,
};
use crate::layout::misc::{
    DWORD_TABLE_PTR, SCROLL_LIST_END, SCROLL_LIST_MOVED, SCROLL_LIST_POS, SLOT_FILE_PTRS, SLOT_NAMES,
};
use crate::layout::multiplayer::GAME_DIR;
use crate::layout::objectives::OBJECTIVE_GFX;
use crate::layout::players::STEAL_COUNTER;
use crate::layout::sprites::SCREEN_STRIDE;
use crate::layout::units::{HUMAN_UNITS_ALIVE, KIND_PAIR_FLAGS, LIST_OWNER, OTHER_UNITS_ALIVE};
use crate::layout::{TICK_COUNTER, sound::CD_DRIVE};
use crate::port::{Ctx, Mem, port};
use crate::savefile::{self, OPEN_FILE, read, write};
use crate::{ai, buildings, campaign, memory, misc, players, projectiles, research, startup, trade, units};
use rl_mem::Global;

/// Two dwords of the saved game header block that follow the tick counter and loop flags.
const SAVE_WORD_508F84: u32 = 0x508f84;
/// Bytes per building record.
const BUILDING_STRIDE: u32 = 0x114;
/// Building slots.
const BUILDING_SLOTS: u32 = 1000;
/// The pointer table entry after the ten slots; its four bytes are the header of a new save.
const SAVE_HEADER_PTR: u32 = SLOT_FILE_PTRS + 0x28;
/// Bytes of a building-type-enabled row and of a unit-kind-pair flags row.
const TYPE_ROW: u32 = 0x16;
const PAIR_ROW: u32 = 0x1a;

/// Open mode string used for the reading calls here.
const MODE_READ_A: u32 = 0x4941d3;
const MODE_READ_B: u32 = 0x4941d6;
const MODE_READ_C: u32 = 0x4941d9;
const MODE_SLOT_SCAN: u32 = 0x494b06;
const MODE_SAVE_READ: u32 = 0x494b03;
const MODE_SAVE_WRITE: u32 = 0x494b23;
const MODE_MAP_READ: u32 = 0x494b3b;
const FMT_SLOT_NAME: u32 = 0x494b09;

/// Copies the string at `src`, with its NUL, to `dst`.
pub(crate) fn copy_str(ctx: &mut Ctx, dst: u32, src: u32) {
    let mut i = 0;
    loop {
        let b = ctx.rd8(src.wrapping_add(i));
        ctx.wr8(dst.wrapping_add(i), b);
        if b == 0 {
            break;
        }
        i += 1;
    }
}

/// Appends the string at `src` to the string at `dst`.
pub(crate) fn append_str(ctx: &mut Ctx, dst: u32, src: u32) {
    let mut end = dst;
    while ctx.rd8(end) != 0 {
        end = end.wrapping_add(1);
    }
    copy_str(ctx, end, src);
}

/// Whether the open call of the savefile helpers succeeded (its AL).
fn opened(ctx: &mut Ctx, path: u32, mode: u32) -> bool {
    savefile::open_port(ctx, path, mode) & 0xff != 0
}

/// `fseek` on the open file from its start.
fn seek_from_start(ctx: &mut Ctx, offset: u32) {
    let f = OPEN_FILE.get(ctx);
    crate::crt::stdio::fseek(ctx, f, offset, 0);
}

/// Size of the open file, leaving the position at its start.
fn open_file_size(ctx: &mut Ctx) -> u32 {
    let f = OPEN_FILE.get(ctx);
    crate::crt::stdio::fseek(ctx, f, 0, 2);
    let f = OPEN_FILE.get(ctx);
    let size = crate::crt::stdio::ftell(ctx, f);
    let f = OPEN_FILE.get(ctx);
    crate::crt::stdio::fseek(ctx, f, 0, 0);
    size
}

/// Reads one record of a length-prefixed block list entry: a word, a word, a size dword, then
/// `size` bytes into a new block. The record (12 bytes) is returned, 0 when either allocation
/// failed.
fn read_block_record(ctx: &mut Ctx) -> u32 {
    let rec = memory::alloc_locked(ctx, 0xc);
    if rec == 0 {
        return 0;
    }
    read(ctx, rec, 2);
    read(ctx, rec + 2, 2);
    read(ctx, rec + 4, 4);
    let size = ctx.rd32(rec + 4);
    let data = memory::alloc_locked(ctx, size);
    ctx.wr32(rec + 8, data);
    if data == 0 {
        return 0;
    }
    let size = ctx.rd32(rec + 4);
    read(ctx, data, size);
    rec
}

/// Guest `0x4186ba`: loads a block file: opens `path`, reads the record count (a word), makes a
/// table of that many pointers and fills it with block records ([`read_block_record`]), stopping
/// at the first that fails. Returns the 8-byte header (count at +0, table at +4), 0 when the file
/// would not open.
#[port(0x4186ba, abi = "eax=path:u32 -> eax", check = 0xe4fc_0f26, clobbers = "eflags")]
pub fn load_block_file(ctx: &mut Ctx, path: u32) -> u32 {
    let head = memory::alloc_locked(ctx, 8);
    if !opened(ctx, path, MODE_READ_A) {
        return 0;
    }
    read(ctx, head, 2);
    let size = (ctx.rd16(head) as u32) << 2;
    let table = memory::alloc_locked(ctx, size);
    ctx.wr32(head + 4, table);
    let mut i: u32 = 0;
    while (i as u16) < ctx.rd16(head) {
        let rec = read_block_record(ctx);
        let table = ctx.rd32(head + 4);
        ctx.wr32(table.wrapping_add((i & 0xffff) * 4), rec);
        if ctx.rd32(table.wrapping_add((i & 0xffff) * 4)) == 0 {
            break;
        }
        i = i.wrapping_add(1);
    }
    savefile::close_open(ctx);
    head
}

/// File names of the six graphics block files (the table at `0x495bc8`).
const BLOCK_FILE_NAMES: u32 = 0x495bc8;

/// The path of block file `i`: the game directory followed by its name, in `buf`.
fn block_file_path(ctx: &mut Ctx, buf: u32, name: u32) {
    copy_str(ctx, buf, GAME_DIR);
    append_str(ctx, buf, name);
}

/// Guest `0x41877a`: loads the six graphics block files (names in the table at `0x495bc8`, under
/// the game directory) into one table: a first pass opens each, reads its record count (a word)
/// and adds it to the total; a second pass reopens each, rereads the count, and reads that many
/// block records ([`read_block_record`]) into the shared pointer table, stopping a file at the
/// first record that fails (closing the file an extra time then). Returns the 8-byte header,
/// 0 when a file in the first pass would not open.
#[port(0x41877a, abi = "-> eax", check = 0x46ac_1f3c, clobbers = "eflags")]
pub fn load_block_files(ctx: &mut Ctx) -> u32 {
    // Six saved registers and 0x130 bytes of locals: path at +0, name table at +0x100, counts
    // at +0x118.
    ctx.with_stack(0x148, |ctx, esp| {
        ctx.direct(|ctx| {
            let counts = esp + 0x118;
            let head = memory::alloc_locked(ctx, 8);
            ctx.wr16(head, 0);
            let mut i: u32 = 0;
            while (i & 0xffff) < 6 {
                let name = ctx.rd32(BLOCK_FILE_NAMES + (i & 0xffff) * 4);
                block_file_path(ctx, esp, name);
                if !opened(ctx, esp, MODE_READ_B) {
                    return 0;
                }
                read(ctx, counts + (i & 0xffff) * 2, 2);
                let n = ctx.rd16(counts + (i & 0xffff) * 2);
                let total = ctx.rd16(head).wrapping_add(n);
                ctx.wr16(head, total);
                i = i.wrapping_add(1);
                savefile::close_open(ctx);
            }
            let size = (ctx.rd16(head) as u32) << 2;
            let table = memory::alloc_locked(ctx, size);
            ctx.wr32(head + 4, table);
            let mut file: u32 = 0;
            let mut idx: u32 = 0;
            while (file & 0xffff) < 6 {
                let name = ctx.rd32(BLOCK_FILE_NAMES + (file & 0xffff) * 4);
                block_file_path(ctx, esp, name);
                opened(ctx, esp, MODE_READ_C);
                read(ctx, counts + (file & 0xffff) * 2, 2);
                let n = ctx.rd16(counts + (file & 0xffff) * 2);
                let mut k: u32 = 0;
                while (k as u16) < n {
                    let rec = read_block_record(ctx);
                    let table = ctx.rd32(head + 4);
                    ctx.wr32(table.wrapping_add((idx & 0xffff) * 4), rec);
                    if ctx.rd32(table.wrapping_add((idx & 0xffff) * 4)) == 0 {
                        savefile::close_open(ctx);
                        break;
                    }
                    idx = idx.wrapping_add(1);
                    k = k.wrapping_add(1);
                }
                file = file.wrapping_add(1);
                savefile::close_open(ctx);
            }
            head
        })
    })
}

/// Guest `0x45a4c1`: sets the text script ([`TEXT_SCRIPT`]) to `script`. For scripts 6 and 9 it
/// loads the double-byte font file `<game dir>\Graphics\<name>` into a locked block
/// ([`OBJECTIVE_GFX`]) and flags the text as double-byte; for any other it clears the flag.
#[port(0x45a4c1, abi = "eax=script:u8", check = 0x0538_fd3e, clobbers = "eax, edi, eflags")]
pub fn load_text_script(ctx: &mut Ctx, script: u8) {
    const TEXT_SCRIPT: Global<u32> = Global::new(0x4e1d94);
    const DOUBLE_BYTE_TEXT: Global<u32> = Global::new(0x4e1d98);
    TEXT_SCRIPT.set(ctx, script as u32);
    let name = match script {
        6 => 0x49488c,
        9 => 0x4948ab,
        _ => {
            DOUBLE_BYTE_TEXT.set(ctx, 0);
            return;
        }
    };
    // Three saved registers and a 0x200 byte path buffer.
    ctx.with_stack(0x20c, |ctx, buf| {
        ctx.call(0x48cfbb, crate::port::Regs::default(), &[buf, 0x494899, GAME_DIR, name]);
        opened(ctx, buf, 0x4948a8);
        let size = open_file_size(ctx);
        let block = memory::alloc_locked(ctx, size);
        read(ctx, block, size);
        savefile::close_open(ctx);
        OBJECTIVE_GFX.set(ctx, block);
        DOUBLE_BYTE_TEXT.set(ctx, 1);
    });
}

/// The version of the save just opened: the header `hdr` (4 bytes) read from it is `SAV` plus a
/// digit; any other file is rewound and has version 0.
fn header_version(ctx: &mut Ctx, hdr: u32) -> i32 {
    if ctx.rd8(hdr) == 0x53 && ctx.rd8(hdr + 1) == 0x41 && ctx.rd8(hdr + 2) == 0x56 {
        ctx.rd8(hdr + 3) as i32 - 0x30
    } else {
        seek_from_start(ctx, 0);
        0
    }
}

/// Fills the ten slot names: for each slot file that opens, its name (read from the file, or
/// `Sauvegarde <n>` for a file older than version 3); for each that does not, string table entry
/// 0x72. `hdr` is the 4 bytes of scratch the header is read into.
fn scan_slot_names(ctx: &mut Ctx, hdr: u32) {
    for slot in 0..10u32 {
        let name = SLOT_NAMES + slot * 0x20;
        let path = ctx.rd32(SLOT_FILE_PTRS + slot * 4);
        if ctx.direct(|ctx| opened(ctx, path, MODE_SLOT_SCAN)) {
            read(ctx, hdr, 4);
            let version = ctx.direct(|ctx| header_version(ctx, hdr));
            if version < 3 {
                ctx.call(0x48cfbb, crate::port::Regs::default(), &[name, FMT_SLOT_NAME, slot + 1]);
            } else {
                read(ctx, name, 0x20);
            }
            ctx.direct(|ctx| savefile::close_open(ctx));
        } else {
            let src = ctx.direct(|ctx| misc::util::dword_table_get(ctx, 0x72));
            copy_str(ctx, name, src);
        }
    }
}

/// Guest `0x46bb3b`: reads the name of each of the ten save slots ([`scan_slot_names`]).
#[port(0x46bb3b, abi = "", check = 0x1f99_ed1f, clobbers = "eax, eflags")]
pub fn read_slot_names(ctx: &mut Ctx) {
    // Six saved registers (the frame pointer among them) and 4 bytes of locals.
    ctx.with_stack(0x1c, |ctx, esp| scan_slot_names(ctx, esp));
}

/// Reads a sequence of rows into a table: `rows` rows of `stride` bytes, preceded by the row
/// size (a word read into `size_at`).
fn read_rows(ctx: &mut Ctx, size_at: u32, table: u32, stride: u32, rows: u32) {
    read(ctx, size_at, 2);
    for i in 0..rows {
        let n = ctx.rd16(size_at) as u32;
        read(ctx, table + i * stride, n);
    }
}

/// Guest `0x46b88d`: loads the saved game in slot `slot`. Clears the game state first (default
/// table, map planes, mini-map buffers, buildings, units, projectiles, messages), then opens the
/// slot file and reads the header (`SAV` plus a version digit, else version 0 and the file
/// rewound), the name (version 3 and later), and, in file order, the mission, tick counter, loop
/// flags, a dword, the view, map and mini-map positions and sizes, the AI zones, the stockpile,
/// the players, the building and unit kind tables, the grid, the units, the building records
/// (a count, a record size, then id and record), the projectiles, map, research, messages,
/// route state, objectives and AI state, and with version 2 the ranking tables (version 6 the
/// clan records, else those are reset). Then it closes the file and rebuilds the building and
/// group state and the mini-map.
#[port(0x46b88d, abi = "eax=slot:u8", check = 0xe6ea_42a4, clobbers = "eax, eflags")]
pub fn load_game(ctx: &mut Ctx, slot: u8) {
    // Three saved registers and 0x38 bytes of locals: the name at +0, a size word at +0x24,
    // +0x28 and +0x30, the building id at +0x2c, the header at +0x20, the count at +0x34.
    ctx.with_stack(0x44, |ctx, esp| {
        ctx.direct(|ctx| {
            OTHER_UNITS_ALIVE.set(ctx, 0xffff);
            HUMAN_UNITS_ALIVE.set(ctx, 0xffff);
            misc::small::reset_default_table(ctx);
            crate::map::reset_planes(ctx);
            crate::minimap::clear_buffers(ctx);
            buildings::reset(ctx);
            units::records::reset_groups_and_units(ctx);
            projectiles::clear_active(ctx);
            crate::messages::clear(ctx);
            let path = ctx.rd32(SLOT_FILE_PTRS + slot as u32 * 4);
            savefile::open_port(ctx, path, MODE_SAVE_READ);
            read(ctx, esp + 0x20, 4);
            let version = header_version(ctx, esp + 0x20);
            if version >= 3 {
                read(ctx, esp, 0x20);
            }
            read(ctx, CAMPAIGN_MISSION.addr, 1);
            read(ctx, TICK_COUNTER.addr, 4);
            read(ctx, LOOP_FLAGS.addr, 4);
            read(ctx, SAVE_WORD_508F84, 4);
            read(ctx, VIEW_X.addr, 2);
            read(ctx, VIEW_Y.addr, 2);
            read(ctx, MAP_WIDTH.addr, 2);
            read(ctx, MAP_HEIGHT.addr, 2);
            read(ctx, MINIMAP_X.addr, 2);
            read(ctx, MINIMAP_Y.addr, 2);
            read(ctx, 0x50d99c, 4);
            read(ctx, STEAL_COUNTER.addr, 4);
            ai::saveload::load_zones(ctx);
            read(ctx, 0x4e2ea8, 0x80);
            players::load(ctx, version as u32);
            read_rows(ctx, esp + 0x30, BUILDING_TYPE_ENABLED.addr, TYPE_ROW, 4);
            read_rows(ctx, esp + 0x28, KIND_PAIR_FLAGS, PAIR_ROW, 4);
            misc::grid_load(ctx);
            savefile::read_units(ctx);
            read(ctx, esp + 0x34, 2);
            read(ctx, esp + 0x24, 2);
            let mut n: u16 = 0;
            while n < ctx.rd16(esp + 0x34) {
                read(ctx, esp + 0x2c, 2);
                let at = 0x49a0c8 + ctx.rd16(esp + 0x2c) as u32 * BUILDING_STRIDE;
                n = n.wrapping_add(1);
                let size = ctx.rd16(esp + 0x24) as u32;
                read(ctx, at, size);
            }
            projectiles::save::load(ctx);
            savefile::read_map(ctx);
            research::load_state(ctx, version as u32);
            savefile::read_messages(ctx);
            savefile::read_route_state(ctx, version as u32);
            crate::objectives::load_state(ctx);
            ai::saveload::load_ai_state(ctx);
            if version >= 2 {
                units::ranking::load_tables(ctx, version as u32);
            }
            if version >= 6 {
                units::ranking::load_clan_records(ctx);
            } else {
                units::ranking::reset_clan_records(ctx);
            }
            savefile::close_open(ctx);
            buildings::upkeep::refresh_all(ctx);
            units::tables::init_all_group_lists(ctx);
            misc::groups_from_grid_all(ctx);
            buildings::refresh_counts(ctx);
            crate::minimap::clamp(ctx);
            misc::slots::layout_slots(ctx, 1);
        })
    });
}

/// Guest `0x46bd45`: writes the saved game to slot `slot`. First refreshes the ten slot names
/// ([`scan_slot_names`]), then opens the slot file for writing and writes the 4-byte header (the
/// pointer table entry after the slots), the new save name, and the same parts in the same order
/// as [`load_game`] reads them, the building records as an active count, the record size and then
/// id and record of each active building.
#[port(0x46bd45, abi = "eax=slot:u8", check = 0x1f99_ed1f, clobbers = "eax, eflags")]
pub fn save_game(ctx: &mut Ctx, slot: u8) {
    // Six saved registers (the frame pointer among them) and 0x40 bytes of locals: the name at -0x40, the header pointer at
    // -0x20, the slot name header at -0x1c, counters at -0x14 and -0x10, sizes at -0xc, -0x8, -0x18.
    ctx.with_stack(0x58, |ctx, esp| {
        let frame = esp + 0x40;
        let header_ptr = ctx.rd32(SAVE_HEADER_PTR);
        ctx.wr32(frame - 0x20, header_ptr);
        scan_slot_names(ctx, frame - 0x1c);
        let path = ctx.rd32(SLOT_FILE_PTRS + slot as u32 * 4);
        ctx.direct(|ctx| savefile::open_port(ctx, path, MODE_SAVE_WRITE));
        write(ctx, frame - 0x20, 4);
        ctx.direct(|ctx| campaign::new_save_name(ctx, esp));
        write(ctx, esp, 0x20);
        write(ctx, CAMPAIGN_MISSION.addr, 1);
        write(ctx, TICK_COUNTER.addr, 4);
        write(ctx, LOOP_FLAGS.addr, 4);
        write(ctx, SAVE_WORD_508F84, 4);
        write(ctx, VIEW_X.addr, 2);
        write(ctx, VIEW_Y.addr, 2);
        write(ctx, MAP_WIDTH.addr, 2);
        write(ctx, MAP_HEIGHT.addr, 2);
        write(ctx, MINIMAP_X.addr, 2);
        write(ctx, MINIMAP_Y.addr, 2);
        write(ctx, 0x50d99c, 4);
        write(ctx, STEAL_COUNTER.addr, 4);
        ctx.direct(|ctx| ai::saveload::save_zones(ctx));
        write(ctx, 0x4e2ea8, 0x80);
        ctx.direct(|ctx| players::save(ctx));
        ctx.wr32(frame - 0xc, TYPE_ROW);
        write(ctx, frame - 0xc, 2);
        for i in 0..4 {
            let n = ctx.rd16(frame - 0xc) as u32;
            write(ctx, BUILDING_TYPE_ENABLED.addr + i * TYPE_ROW, n);
        }
        ctx.wr32(frame - 8, PAIR_ROW);
        write(ctx, frame - 8, 2);
        for i in 0..4 {
            let n = ctx.rd16(frame - 8) as u32;
            write(ctx, KIND_PAIR_FLAGS + i * PAIR_ROW, n);
        }
        ctx.direct(|ctx| misc::grid_save(ctx));
        ctx.direct(|ctx| savefile::write_units(ctx));
        ctx.wr32(frame - 0x10, 0);
        ctx.wr32(frame - 0x14, 0);
        while (ctx.rd16(frame - 0x10) as u32) < BUILDING_SLOTS {
            let id = ctx.rd16(frame - 0x10);
            if ctx.direct(|ctx| buildings::is_active(ctx, id)) != 0 {
                let n = ctx.rd32(frame - 0x14);
                ctx.wr32(frame - 0x14, n.wrapping_add(1));
            }
            let i = ctx.rd32(frame - 0x10);
            ctx.wr32(frame - 0x10, i.wrapping_add(1));
        }
        write(ctx, frame - 0x14, 2);
        ctx.wr32(frame - 0x18, BUILDING_STRIDE);
        write(ctx, frame - 0x18, 2);
        ctx.wr32(frame - 0x10, 0);
        while (ctx.rd16(frame - 0x10) as u32) < BUILDING_SLOTS {
            let id = ctx.rd16(frame - 0x10);
            if ctx.direct(|ctx| buildings::is_active(ctx, id)) != 0 {
                write(ctx, frame - 0x10, 2);
                let id = ctx.rd16(frame - 0x10) as u32;
                let size = ctx.rd16(frame - 0x18) as u32;
                write(ctx, 0x49a0c8 + id * BUILDING_STRIDE, size);
            }
            let i = ctx.rd32(frame - 0x10);
            ctx.wr32(frame - 0x10, i.wrapping_add(1));
        }
        ctx.direct(|ctx| projectiles::save::save(ctx));
        ctx.direct(|ctx| savefile::write_map(ctx));
        ctx.direct(|ctx| research::save_state(ctx));
        ctx.direct(|ctx| savefile::write_messages(ctx));
        ctx.direct(|ctx| units::route::save_state(ctx));
        ctx.direct(|ctx| crate::objectives::save_state(ctx));
        ctx.direct(|ctx| ai::saveload::save_ai_state(ctx));
        ctx.direct(|ctx| units::ranking::save_tables(ctx));
        ctx.direct(|ctx| units::ranking::save_clan_records(ctx));
        ctx.direct(|ctx| savefile::close_open(ctx));
    });
}

/// The path of the map file of `mission`: the CD drive prefix followed by the map name.
fn mission_map_path(ctx: &mut Ctx, buf: u32, name: u32, mission: u8) {
    campaign::map_name(ctx, mission, name);
    copy_str(ctx, buf, CD_DRIVE.addr);
    append_str(ctx, buf, name);
}

/// Guest `0x46c08c`: moves to the next campaign mission ([`CAMPAIGN_MISSION`] plus one, a byte)
/// and tells whether its map file exists on the CD ([`savefile::exists`]); bits 8-31 of the
/// result are those of the close of the probe.
#[port(0x46c08c, abi = "-> eax", check = 0xa675_b4ff, clobbers = "eflags")]
pub fn next_mission_exists(ctx: &mut Ctx) -> u32 {
    // Four saved registers and 0x120 bytes of locals: the path at +0, the map name at +0x100.
    ctx.with_stack(0x130, |ctx, esp| {
        let mission = CAMPAIGN_MISSION.get(ctx).wrapping_add(1);
        CAMPAIGN_MISSION.set(ctx, mission);
        mission_map_path(ctx, esp, esp + 0x100, mission);
        let r = savefile::exists(ctx, esp);
        (r & !0xff) | (r & 0xff != 0) as u32
    })
}

/// Guest `0x46c2cf`: loads the map file of the current mission from the CD: clears the game
/// state like [`load_game`], skips the first 4 bytes, reads the tile flags, images, classes and
/// aux planes (tiles of class 0x36 become class 0x42 with aux 1), the starting stock of food,
/// stone and metal for the four clans, the map size, the view of the list owner (the other
/// clans' views are read and dropped), the building records, the units, the footprints, the AI
/// tables and the objectives. Then it puts the map objects back, rebuilds the group lists and
/// building counts, and sets up the diplomacy, clan AI and trade. A map that will not open leaves
/// the state cleared.
#[port(0x46c2cf, abi = "", check = 0x011a_7965, clobbers = "eax, eflags")]
pub fn load_mission_map(ctx: &mut Ctx) {
    // Five saved registers and 0x12c bytes of locals: the path at +0, the map name at +0x100,
    // the building count at +0x11c, the record size at +0x114, the word buffers at +0x118,
    // +0x120 and +0x124, the mission at +0x128.
    ctx.with_stack(0x140, |ctx, esp| {
        ctx.direct(|ctx| {
            let mission = CAMPAIGN_MISSION.get(ctx);
            mission_map_path(ctx, esp, esp + 0x100, mission);
            OTHER_UNITS_ALIVE.set(ctx, 0xffff);
            HUMAN_UNITS_ALIVE.set(ctx, 0xffff);
            misc::small::reset_default_table(ctx);
            crate::map::reset_planes(ctx);
            crate::minimap::clear_buffers(ctx);
            buildings::reset(ctx);
            units::records::reset_groups_and_units(ctx);
            projectiles::clear_active(ctx);
            crate::messages::clear(ctx);
            units::ranking::reset_clan_records(ctx);
            if !opened(ctx, esp, MODE_MAP_READ) {
                return;
            }
            seek_from_start(ctx, 4);
            let p = TILE_FLAGS_PTR.get(ctx);
            read(ctx, p, 0x10000);
            let p = TILE_IMAGES_PTR.get(ctx);
            read(ctx, p, 0x20000);
            let p = TILE_CLASS_PTR.get(ctx);
            read(ctx, p, 0x10000);
            let p = TILE_AUX_PTR.get(ctx);
            read(ctx, p, 0x10000);
            for i in 0..0x10000u32 {
                let class = TILE_CLASS_PTR.get(ctx).wrapping_add(i);
                if ctx.rd8(class) == 0x36 {
                    ctx.wr8(class, 0x42);
                    let aux = TILE_AUX_PTR.get(ctx).wrapping_add(i);
                    ctx.wr8(aux, 1);
                }
            }
            for kind in [1u8, 2, 0] {
                for clan in 0..4u16 {
                    read(ctx, esp + 0x118, 2);
                    let amount = ctx.rd16(esp + 0x118);
                    stock::set(ctx, kind, amount, clan);
                }
            }
            read(ctx, MAP_WIDTH.addr, 2);
            read(ctx, MAP_HEIGHT.addr, 2);
            for clan in 0..4u16 {
                if clan as u32 == LIST_OWNER.get(ctx) as u32 {
                    read(ctx, VIEW_X.addr, 2);
                    read(ctx, VIEW_Y.addr, 2);
                } else {
                    read(ctx, esp + 0x124, 2);
                    read(ctx, esp + 0x124, 2);
                }
            }
            crate::map::regions::number_regions(ctx);
            read(ctx, esp + 0x11c, 2);
            read(ctx, esp + 0x114, 2);
            let mut n: u16 = 0;
            while n < ctx.rd16(esp + 0x11c) {
                read(ctx, esp + 0x120, 2);
                let at = 0x49a0c8 + ctx.rd16(esp + 0x120) as u32 * BUILDING_STRIDE;
                n = n.wrapping_add(1);
                let size = ctx.rd16(esp + 0x114) as u32;
                read(ctx, at, size);
            }
            savefile::read_units_resetting(ctx);
            crate::map::footprint::load(ctx);
            ai::saveload::load_zones_b(ctx);
            ai::saveload::load_table_v1(ctx);
            ai::saveload::load_zones(ctx);
            crate::objectives::load_mission(ctx);
            ai::saveload::skip_16(ctx);
            ai::saveload::load_word_rows(ctx);
            ai::saveload::load_monster_timers(ctx);
            savefile::close_open(ctx);
            startup::restore_map_objects(ctx, esp);
            units::tables::init_all_group_lists(ctx);
            buildings::refresh_counts(ctx);
            units::ranking::save(ctx);
            players::restore_diplomacy(ctx);
            ai::planner::init_clans(ctx);
            trade::reset_all(ctx);
        })
    });
}

/// Guest `0x46c5e3`: loads the map file `path` (a name; the game directory is the base for a
/// name ending in the mission map extension, else the CD drive) like [`load_mission_map`], but
/// with the mission set to 0x32, the research state unlocked when the selection byte is set, the
/// clan records reset first, and the research restored afterwards. A map that will not open
/// leaves the state cleared.
#[port(0x46c5e3, abi = "eax=path:u32", check = 0x46ac_1f3c, clobbers = "eax, eflags")]
pub fn load_map_file(ctx: &mut Ctx, path: u32) {
    // Six saved registers, the saved path and 0x114 bytes of locals: the file path at +4, the
    // word buffers at +0x104, +0x108 (building count), +0x10c, +0x110 (id) and +0x114 (size).
    ctx.with_stack(0x130, |ctx, esp| {
        let buf = esp + 4;
        OTHER_UNITS_ALIVE.set(ctx, 0xffff);
        HUMAN_UNITS_ALIVE.set(ctx, 0xffff);
        misc::small::reset_default_table(ctx);
        crate::map::reset_planes(ctx);
        crate::minimap::clear_buffers(ctx);
        buildings::reset(ctx);
        units::records::reset_groups_and_units(ctx);
        projectiles::clear_active(ctx);
        crate::messages::clear(ctx);
        for row in 0..4u32 {
            for col in 0..PAIR_ROW {
                ctx.wr8(KIND_PAIR_FLAGS + row * PAIR_ROW + col, 0);
            }
        }
        for row in 0..4u32 {
            for col in 0..TYPE_ROW {
                ctx.wr8(BUILDING_TYPE_ENABLED.addr + row * TYPE_ROW + col, 0);
            }
        }
        misc::grid_clear_all(ctx);
        research::reset_copy(ctx);
        units::ranking::clear(ctx);
        CAMPAIGN_MISSION.set(ctx, 0x32);
        if misc::selection(ctx) != 0 {
            research::unlock_all(ctx);
            research::copy_states(ctx);
        }
        units::ranking::reset_clan_records(ctx);
        let mut len = 0;
        while ctx.rd8(path.wrapping_add(len)) != 0 {
            len += 1;
        }
        let base = if crate::crt::string::stricmp(ctx, path.wrapping_add(len).wrapping_sub(4), 0x494b3e) == 0 {
            GAME_DIR
        } else {
            CD_DRIVE.addr
        };
        copy_str(ctx, buf, base);
        append_str(ctx, buf, 0x494b43);
        append_str(ctx, buf, path);
        if !opened(ctx, buf, 0x494b4b) {
            return;
        }
        seek_from_start(ctx, 4);
        let p = TILE_FLAGS_PTR.get(ctx);
        read(ctx, p, 0x10000);
        let p = TILE_IMAGES_PTR.get(ctx);
        read(ctx, p, 0x20000);
        let p = TILE_CLASS_PTR.get(ctx);
        read(ctx, p, 0x10000);
        let p = TILE_AUX_PTR.get(ctx);
        read(ctx, p, 0x10000);
        for i in 0..0x10000u32 {
            let class = TILE_CLASS_PTR.get(ctx).wrapping_add(i);
            if ctx.rd8(class) == 0x36 {
                ctx.wr8(class, 0x42);
                let aux = TILE_AUX_PTR.get(ctx).wrapping_add(i);
                ctx.wr8(aux, 1);
            }
        }
        for kind in [1u8, 2, 0] {
            for clan in 0..4u16 {
                read(ctx, esp + 0x10c, 2);
                let amount = ctx.rd16(esp + 0x10c);
                stock::set(ctx, kind, amount, clan);
            }
        }
        read(ctx, MAP_WIDTH.addr, 2);
        read(ctx, MAP_HEIGHT.addr, 2);
        for clan in 0..4u16 {
            if clan as u32 == LIST_OWNER.get(ctx) as u32 {
                read(ctx, VIEW_X.addr, 2);
                read(ctx, VIEW_Y.addr, 2);
            } else {
                read(ctx, esp + 0x104, 2);
                read(ctx, esp + 0x104, 2);
            }
        }
        crate::map::regions::number_regions(ctx);
        read(ctx, esp + 0x108, 2);
        read(ctx, esp + 0x114, 2);
        let mut n: u16 = 0;
        while n < ctx.rd16(esp + 0x108) {
            read(ctx, esp + 0x110, 2);
            let at = 0x49a0c8 + ctx.rd16(esp + 0x110) as u32 * BUILDING_STRIDE;
            n = n.wrapping_add(1);
            let size = ctx.rd16(esp + 0x114) as u32;
            read(ctx, at, size);
        }
        savefile::read_units_resetting(ctx);
        crate::map::footprint::load(ctx);
        ai::saveload::load_zones_b(ctx);
        ai::saveload::load_table_v1(ctx);
        ai::saveload::load_zones(ctx);
        crate::objectives::load_mission(ctx);
        ai::saveload::skip_16(ctx);
        ai::saveload::load_word_rows(ctx);
        ai::saveload::load_monster_timers(ctx);
        savefile::close_open(ctx);
        startup::restore_map_objects(ctx, buf);
        units::tables::init_all_group_lists(ctx);
        buildings::refresh_counts(ctx);
        research::restore_and_apply(ctx);
        ai::planner::init_clans(ctx);
        trade::reset_all(ctx);
    });
}

/// Guest `0x475302`: reads the 0x2be bytes of tile image flags (the pointer [`TILE_IMAGE_FLAGS_PTR`])
/// from the file at `0x509394`.
#[port(0x475302, abi = "", check = 0x45cc_172f, clobbers = "eax, eflags")]
pub fn load_tile_image_flags(ctx: &mut Ctx) {
    opened(ctx, 0x509394, 0x494da4);
    let p = TILE_IMAGE_FLAGS_PTR.get(ctx);
    read(ctx, p, 0x2be);
    savefile::close_open(ctx);
}

/// Guest `0x475620`: reads the 0x2be bytes of terrain image values ([`TERRAIN_IMAGE_VALUE`]) from
/// the file of the colour map, a name under the game directory.
#[port(0x475620, abi = "", check = 0x66c5_021f, clobbers = "eax, eflags")]
pub fn load_terrain_image_values(ctx: &mut Ctx) {
    // Four saved registers and a 0x100 byte path buffer.
    ctx.with_stack(0x110, |ctx, buf| {
        ctx.direct(|ctx| {
            copy_str(ctx, buf, GAME_DIR);
            append_str(ctx, buf, 0x494daa);
            opened(ctx, buf, 0x494db7);
            read(ctx, TERRAIN_IMAGE_VALUE.addr, 0x2be);
            savefile::close_open(ctx);
        })
    });
}

/// Guest `0x479383`: loads the language text for `script`: a table of one 0x100 byte buffer per
/// line ([`LINE_COUNT`] lines, all emptied), the lines of the language file (when it opens), then
/// the text script itself ([`load_text_script`]).
#[port(0x479383, abi = "eax=script:u8", check = 0xce6b_79c6, clobbers = "eax, edi, eflags")]
pub fn load_text_tables(ctx: &mut Ctx, script: u8) {
    const LINE_COUNT: Global<u16> = Global::new(0x4973ec);
    let lines = LINE_COUNT.get(ctx);
    let table = memory::alloc_locked(ctx, (lines as u32) << 2);
    DWORD_TABLE_PTR.set(ctx, table);
    let mut i: u16 = 0;
    while i < lines {
        let block = memory::alloc_locked(ctx, 0x100);
        let table = DWORD_TABLE_PTR.get(ctx);
        ctx.wr32(table.wrapping_add(i as u32 * 4), block);
        i = i.wrapping_add(1);
    }
    let mut i: u16 = 0;
    while i < LINE_COUNT.get(ctx) {
        let table = DWORD_TABLE_PTR.get(ctx);
        let line = ctx.rd32(table.wrapping_add(i as u32 * 4));
        ctx.wr8(line, 0);
        i = i.wrapping_add(1);
    }
    if opened(ctx, 0x494df8, 0x494df5) {
        let ebx = DWORD_TABLE_PTR.get(ctx);
        crate::text::load_section(ctx, script, ebx);
        savefile::close_open(ctx);
    }
    load_text_script(ctx, script);
}

/// Guest `0x4798e9`: loads a palette file `path`: the tag `Pie`, 4 bytes skipped, a word count
/// and that many 3-byte colours into `dst`, each component shifted left by 2 (6-bit to 8-bit);
/// colour 0 is then set to black. A bad tag leaves the file open.
#[port(0x4798e9, abi = "eax=path:u32, edx=dst:u32", check = 0xc88d_9ebc, clobbers = "eax, edx, eflags")]
pub fn load_palette(ctx: &mut Ctx, path: u32, dst: u32) {
    // Two saved registers and 8 bytes of locals: the count at +0, a tag byte at +4.
    ctx.with_stack(0x10, |ctx, esp| {
        ctx.direct(|ctx| {
            if !opened(ctx, path, 0x494e2f) {
                return;
            }
            for tag in [0x50u8, 0x69, 0x65] {
                read(ctx, esp + 4, 1);
                if ctx.rd8(esp + 4) != tag {
                    return;
                }
            }
            let f = OPEN_FILE.get(ctx);
            crate::crt::stdio::fseek(ctx, f, 4, 1);
            read(ctx, esp, 2);
            let count = ctx.rd16(esp) as u32;
            read(ctx, dst, count * 3);
            savefile::close_open(ctx);
            let mut i: u16 = 0;
            while i < ctx.rd16(esp) {
                let at = dst.wrapping_add(i as u32 * 3);
                for k in 0..3 {
                    let v = ctx.rd8(at + k);
                    ctx.wr8(at + k, v << 2);
                }
                i = i.wrapping_add(1);
            }
            ctx.wr8(dst.wrapping_add(2), 0);
            ctx.wr8(dst.wrapping_add(1), 0);
            ctx.wr8(dst, 0);
        })
    });
}

/// Guest `0x4799c4`: loads the picture file `path` into the 8-bit surface at `dst`. A name with
/// the bitmap extension goes to the checked loader (800 by 600, no palette). Otherwise the file
/// is tag `Pie`, three words (width, height, one more), 0x300 bytes of palette skipped, then
/// run-length packed rows: a token with the top bit clear is followed by that many plus one
/// literal bytes, one with it set by one byte repeated 1 minus the token (mod 256) times. A row
/// of `width` bytes is gathered on the stack and copied to the surface (stride
/// [`SCREEN_STRIDE`] bytes) each time it fills. A bad tag leaves the file open.
#[port(0x4799c4, abi = "eax=path:u32, edx=dst:u32", check = 0xe2b0_c658, clobbers = "eax, edx, eflags")]
pub fn load_picture(ctx: &mut Ctx, path: u32, dst: u32) {
    // Five saved registers and 0x42c bytes of locals: the row buffer at +0, the word fields at
    // +0x414 (height), +0x418 and +0x41c (width), the run length at +0x420, the run byte at
    // +0x424 and the token at +0x428.
    ctx.with_stack(0x440, |ctx, esp| {
        ctx.direct(|ctx| {
            let mut len = 0;
            while ctx.rd8(path.wrapping_add(len)) != 0 {
                len += 1;
            }
            if crate::crt::string::stricmp(ctx, path.wrapping_add(len).wrapping_sub(4), 0x494e32) == 0 {
                misc::animation::load_image_checked(ctx, path, dst, 0x320, 0x258, 0);
                return;
            }
            if !opened(ctx, path, 0x494e37) {
                return;
            }
            for tag in [0x50u8, 0x69, 0x65] {
                read(ctx, esp + 0x428, 1);
                if ctx.rd8(esp + 0x428) != tag {
                    return;
                }
            }
            read(ctx, esp + 0x41c, 2);
            read(ctx, esp + 0x414, 2);
            read(ctx, esp + 0x418, 2);
            let f = OPEN_FILE.get(ctx);
            crate::crt::stdio::fseek(ctx, f, 0x300, 1);
            let width = ctx.rd16(esp + 0x41c);
            let total = ctx.rd16(esp + 0x414) as u32 * width as u32;
            let mut put = esp;
            let mut row = dst;
            let mut filled: u32 = 0;
            let mut done: u32 = 0;
            while done < total {
                read(ctx, esp + 0x428, 1);
                let token = ctx.rd8(esp + 0x428);
                let n = if token & 0x80 != 0 {
                    let n = 1u8.wrapping_sub(token);
                    ctx.wr8(esp + 0x428, n);
                    ctx.wr8(esp + 0x420, n);
                    read(ctx, esp + 0x424, 1);
                    let b = ctx.rd8(esp + 0x424);
                    crate::crt::string::memset(ctx, put, b, n as u32);
                    n
                } else {
                    let n = token.wrapping_add(1);
                    ctx.wr8(esp + 0x428, n);
                    read(ctx, put, n as u32);
                    ctx.wr8(esp + 0x420, n);
                    n
                };
                put = put.wrapping_add(n as u32);
                filled = filled.wrapping_add(n as u32);
                if filled as u16 >= width {
                    let stride = SCREEN_STRIDE.get(ctx);
                    for k in 0..stride {
                        let b = ctx.rd8(esp.wrapping_add(k));
                        ctx.wr8(row.wrapping_add(k), b);
                    }
                    row = row.wrapping_add(stride);
                    put = esp;
                    filled = 0;
                }
                done = done.wrapping_add(n as u32);
            }
            savefile::close_open(ctx);
        })
    });
}

/// Guest `0x47c4b7`: loads the text page `n` into the scroll list: the file name is a template
/// with `n` as two decimal digits, looked up on the CD drive and else under the game directory.
/// If it opens, 0x3e80 bytes are read, the list is cut at its first zero byte, a carriage
/// return becomes a zero, and each line feed ends a line and starts the next (the list at
/// `0x511828` points at the line starts; its count is [`SCROLL_LIST_END`]). The list is then
/// padded with pointers to an empty string up to a multiple of 0x12. The scroll position is reset.
#[port(0x47c4b7, abi = "eax=n:u8", check = 0xf91a_6ccd, clobbers = "eax, eflags")]
pub fn load_scroll_text(ctx: &mut Ctx, n: u8) {
    const TEXT: u32 = 0x50d9a4;
    const LIST: u32 = 0x511828;
    // Five saved registers and 0x114 bytes of locals: the path at +0, the file name at +0x100.
    ctx.with_stack(0x128, |ctx, esp| {
        ctx.direct(|ctx| {
            let name = esp + 0x100;
            for k in 0..19 {
                let b = ctx.rd8(0x498430 + k);
                ctx.wr8(name + k, b);
            }
            ctx.wr8(name + 0xc, n / 10 + 0x30);
            ctx.wr8(name + 0xd, n % 10 + 0x30);
            copy_str(ctx, esp, CD_DRIVE.addr);
            append_str(ctx, esp, name);
            if !opened(ctx, esp, 0x494f00) {
                copy_str(ctx, esp, GAME_DIR);
                append_str(ctx, esp, name);
            }
            SCROLL_LIST_POS.set(ctx, 0);
            crate::crt::string::memset(ctx, TEXT, 0, 0x3e80);
            if !opened(ctx, esp, 0x494f03) {
                return;
            }
            read(ctx, TEXT, 0x3e80);
            savefile::close_open(ctx);
            SCROLL_LIST_END.set(ctx, 0);
            SCROLL_LIST_MOVED.set(ctx, 1);
            ctx.wr32(LIST, TEXT);
            let mut i: u32 = 0;
            while i < 0x3e80 {
                let c = ctx.rd8(TEXT + i) as i8;
                if c == 0 {
                    break;
                }
                if c == 0xd {
                    ctx.wr8(TEXT + i, 0);
                }
                if ctx.rd8(TEXT + i) as i8 == 0xa {
                    ctx.wr8(TEXT + i, 0);
                    let end = SCROLL_LIST_END.get(ctx).wrapping_add(1);
                    SCROLL_LIST_END.set(ctx, end);
                    ctx.wr32(LIST + end as u32 * 4, TEXT + i + 1);
                }
                i += 1;
            }
            while !(SCROLL_LIST_END.get(ctx) as u32).is_multiple_of(0x12) {
                let end = SCROLL_LIST_END.get(ctx).wrapping_add(1);
                SCROLL_LIST_END.set(ctx, end);
                ctx.wr32(LIST + end as u32 * 4, 0x494f06);
            }
        })
    });
}

/// Guest `0x47d1a4`: loads the AI script file at `0x494f28` with names resolved; its result (0 or
/// an error code, see [`ai::saveload::load_script`]).
#[port(0x47d1a4, abi = "-> eax", check = 0xf202_df8c, clobbers = "eflags")]
pub fn load_ai_script_default(ctx: &mut Ctx) -> u32 {
    ai::saveload::load_script(ctx, 0x494f28, 1)
}

/// The texts copied into the file-name buffer (`0x496498`) and the directory buffer (`0x4e1820`).
const OPEN_NAME_INIT: u32 = 0x4947bc;
const OPEN_DIR_INIT: u32 = 0x4947bd;
/// File-name buffer, dialog title, directory buffer, the open-dialog record and the dword holding
/// its instance handle.
const OPEN_NAME_BUF: u32 = 0x496498;
const OPEN_TITLE: u32 = 0x496598;
const OPEN_DIR_BUF: u32 = 0x4e1820;
const OPEN_DIALOG: u32 = 0x4e17d4;
const OPEN_INSTANCE: u32 = 0x4e17d0;
/// Texts the dialog record points at: initial directory, filter, default extension, error text.
const OPEN_INIT_DIR: u32 = 0x4947be;
const OPEN_FILTER: u32 = 0x4947c4;
const OPEN_DEF_EXT: u32 = 0x4947d8;
const OPEN_ERROR_TEXT: u32 = 0x4947de;
/// The `GetOpenFileNameA` import thunk, and the import slots of the other imports used here.
const GET_OPEN_FILE_NAME: u32 = 0x493a2a;
const IAT_OPEN_FILE: u32 = 0x5231e0;
const IAT_LCLOSE: u32 = 0x5231f0;
const IAT_MESSAGE_BOX: u32 = 0x5232b0;
const IAT_SET_FOCUS: u32 = 0x5232cc;
const IAT_SHOW_WINDOW: u32 = 0x5232d4;

/// Calls the import whose address is stored in the import slot `slot`; its result.
fn call_import(ctx: &mut Ctx, slot: u32, stack: &[u32]) -> u32 {
    let target = ctx.rd32(slot);
    ctx.call(target, crate::port::Regs::default(), stack).eax
}

/// Restores and focuses the game window; `SetFocus`'s result.
fn restore_window(ctx: &mut Ctx) -> u32 {
    let window = crate::layout::sound::MAIN_WINDOW.get(ctx);
    call_import(ctx, IAT_SHOW_WINDOW, &[window, 9]);
    let window = crate::layout::sound::MAIN_WINDOW.get(ctx);
    call_import(ctx, IAT_SET_FOCUS, &[window])
}

/// Guest `0x4408c8`: the debug "open map" command: minimises the game window, shows the file
/// open dialog (starting in the current directory), and when a file is chosen and opens, loads it
/// with [`load_map_file`] and restores the directory. The window is restored and focused in every
/// case. Returns the low byte 1 when a map was loaded, 0 otherwise (the rest is `SetFocus`'s
/// result).
#[port(0x4408c8, abi = "-> eax", check = 0x46ac_1f3c, clobbers = "eflags")]
pub fn open_map_dialog(ctx: &mut Ctx) -> u32 {
    use crate::layout::sound::MAIN_WINDOW;
    // Six saved registers and 0x184 bytes of locals: the current-directory buffer (0xfa bytes)
    // at the bottom and an `OFSTRUCT` at +0xfc.
    ctx.with_stack(0x18 + 0x184, |ctx, local| {
        let window = MAIN_WINDOW.get(ctx);
        call_import(ctx, IAT_SHOW_WINDOW, &[window, 6]);
        let window = MAIN_WINDOW.get(ctx);
        call_import(ctx, IAT_SET_FOCUS, &[window]);
        copy_str(ctx, OPEN_NAME_BUF, OPEN_NAME_INIT);
        copy_str(ctx, OPEN_DIR_BUF, OPEN_DIR_INIT);
        // The dialog record (`OPENFILENAMEA`).
        let d = OPEN_DIALOG;
        let window = MAIN_WINDOW.get(ctx);
        let instance = ctx.rd32(OPEN_INSTANCE);
        ctx.wr32(d, 0x4c);
        ctx.wr32(d + 0x1c, OPEN_NAME_BUF);
        ctx.wr32(d + 0x20, 0x100);
        ctx.wr32(d + 0x28, 0x100);
        ctx.wr32(d + 0x30, OPEN_FILTER);
        ctx.wr32(d + 0x4, window);
        ctx.wr32(d + 0xc, OPEN_TITLE);
        ctx.wr32(d + 0x10, 0);
        ctx.wr32(d + 0x14, 0);
        ctx.wr32(d + 0x24, OPEN_DIR_BUF);
        ctx.wr16(d + 0x38, 0);
        ctx.wr16(d + 0x3a, 0);
        ctx.wr32(d + 0x34, 0x1804);
        ctx.wr32(d + 0x8, instance);
        ctx.wr32(d + 0x40, 0);
        ctx.wr32(d + 0x18, 1);
        ctx.wr32(d + 0x3c, OPEN_DEF_EXT);
        ctx.wr32(d + 0x2c, OPEN_INIT_DIR);
        crate::crt::io::getcwd(ctx, local, 0xfa);
        let chosen = ctx.call(GET_OPEN_FILE_NAME, crate::port::Regs::default(), &[d]).eax;
        if chosen == 0 {
            return restore_window(ctx) & !0xff;
        }
        let name = ctx.rd32(d + 0x1c);
        let file = call_import(ctx, IAT_OPEN_FILE, &[name, local + 0xfc, 0]);
        if file == u32::MAX {
            let window = MAIN_WINDOW.get(ctx);
            call_import(ctx, IAT_MESSAGE_BOX, &[window, OPEN_ERROR_TEXT, 0, 0]);
            crate::crt::io::chdir(ctx, local);
            return restore_window(ctx) & !0xff;
        }
        call_import(ctx, IAT_LCLOSE, &[file]);
        let name = ctx.rd32(d + 0x1c);
        load_map_file(ctx, name);
        crate::crt::io::chdir(ctx, local);
        (restore_window(ctx) & !0xff) | 1
    })
}
