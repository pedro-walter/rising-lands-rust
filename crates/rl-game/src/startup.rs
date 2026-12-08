//! Allocation and release of the map tables and the lists of the main loop's set-up and
//! shutdown (P3-014).

use crate::crt::string::strnicmp;
use crate::layout::map::{MAP_ENTRIES_PTR, MAP_ENTRY_COUNT};
use crate::layout::video::{BLOCK_A, BLOCK_B};
use crate::memory;
use crate::port::{Ctx, Mem, port};
use crate::video;
use rl_host::win32::c_string;

/// Guest `0x40f558`: allocates the two locked blocks [`BLOCK_A`] (0x400 bytes) and [`BLOCK_B`]
/// (0x1770 bytes), then creates the 800x600 screen for window `hwnd` ([`video::create_screen`];
/// its result is dropped).
#[port(0x40f558, frame = 0x8, abi = "eax=hwnd:u32", check = 0xfe11_76d4, clobbers = "eax, eflags")]
pub fn alloc_blocks(ctx: &mut Ctx, hwnd: u32) {
    let a = memory::alloc_locked(ctx, 0x400);
    BLOCK_A.set(ctx, a);
    let b = memory::alloc_locked(ctx, 0x1770);
    BLOCK_B.set(ctx, b);
    // The screen code puts its surface description below the original's two saved registers.
    video::create_screen(ctx, hwnd, 1);
}

/// Guest `0x40f589`: frees the two locked blocks at [`BLOCK_A`] and [`BLOCK_B`] (clearing each
/// pointer) and releases the DirectDraw objects.
#[port(0x40f589, check = 0x05f1_f0cd, clobbers = "eax, eflags")]
pub fn release_blocks(ctx: &mut Ctx) {
    for block in [BLOCK_A, BLOCK_B] {
        let p = block.get(ctx);
        if p != 0 {
            memory::free_locked(ctx, p);
            block.set(ctx, 0);
        }
    }
    video::release_all(ctx);
}

/// Guest `0x40fa18`: allocates the table of four-byte map entries, [`MAP_ENTRY_COUNT`] of them.
#[port(0x40fa18, check = 0x61c2_97c9, clobbers = "eax, eflags")]
pub fn alloc_map_entries(ctx: &mut Ctx) {
    let size = (MAP_ENTRY_COUNT.get(ctx) as u32) << 2;
    let p = memory::alloc_locked(ctx, size);
    MAP_ENTRIES_PTR.set(ctx, p);
}

/// Guest `0x40fa2e`: frees the table of map entries ([`MAP_ENTRIES_PTR`]; the pointer is kept).
#[port(0x40fa2e, check = 0xf8d2_cebb, clobbers = "eax, eflags")]
pub fn free_map_entries(ctx: &mut Ctx) {
    let p = MAP_ENTRIES_PTR.get(ctx);
    memory::free_locked(ctx, p);
}

/// Guest `0x418a12`: frees a table record: a word count at +0 and a pointer at +4 to that many
/// pointers to records, each owning a block at +8. Each owned block, each record, the pointer
/// table and the table record itself are freed; a null `table` does nothing. (A table of `n`
/// entries is cleared to 0 before its pointer array goes.)
#[port(0x418a12, frame = 0x14, abi = "eax=table:u32", check = 0xd87a_9243, clobbers = "eax, eflags")]
pub fn free_table(ctx: &mut Ctx, table: u32) {
    if table == 0 {
        return;
    }
    let count = ctx.rd16(table);
    let mut i: u32 = 0;
    while (i as u16) < count {
        let ptr = ctx.rd32(table.wrapping_add(4));
        let rec = ctx.rd32(ptr.wrapping_add((i & 0xffff).wrapping_mul(4)));
        if rec != 0 {
            let block = ctx.rd32(rec.wrapping_add(8));
            if block != 0 {
                memory::free_locked(ctx, block);
            }
            memory::free_locked(ctx, rec);
        }
        i += 1;
    }
    ctx.wr16(table, 0);
    let ptrs = ctx.rd32(table.wrapping_add(4));
    if ptrs != 0 {
        memory::free_locked(ctx, ptrs);
    }
    memory::free_locked(ctx, table);
}

/// The root path template of the drive scan (`"a:\\"`; its first byte is replaced).
const ROOT_TEMPLATE: u32 = 0x496cd8;
/// `DRIVE_CDROM`.
const DRIVE_CDROM: u32 = 5;
/// The size of the label buffer and the file system name buffer of the drive scan.
const LABEL_SIZE: u32 = 0x1f;
const FS_NAME_SIZE: u32 = 8;

/// Guest `0x4584f0`: the number of the first CD-ROM drive from `d:` to `z:` (3-25) whose volume
/// label starts with the string at `name` (compared without case over its length), or -1 (also
/// when `name` is empty). Critical-error boxes are off during the scan.
///
/// The original keeps the root path, the label and the other volume outputs in its frame, which
/// the port reproduces (the frame is 0x40 bytes below six saved registers).
#[port(0x4584f0, abi = "eax=name:u32 -> eax", check = 0x4ab0_a2b6, clobbers = "eflags")]
pub fn find_cd_drive(ctx: &mut Ctx, name: u32) -> u32 {
    ctx.with_stack(0x58, |ctx, esp| {
        let (label, fs_name, serial, root, drive_at, found_at) =
            (esp, esp + 0x20, esp + 0x2c, esp + 0x28, esp + 0x38, esp + 0x3c);
        ctx.wr8(found_at, 0);
        let template = ctx.rd32(ROOT_TEMPLATE);
        ctx.wr32(root, template);
        let mut len = 0u32;
        while ctx.rd8(name.wrapping_add(len)) != 0 {
            len += 1;
        }
        if len == 0 {
            return u32::MAX;
        }
        let mode = ctx.host().win32.set_error_mode(1);
        let mut drive: u32 = 3;
        ctx.wr32(drive_at, drive);
        let mut found = false;
        while !found && (drive as i32) < 0x1a {
            ctx.wr8(root, (drive as u8).wrapping_add(b'a'));
            let path = ctx.host_cstr(root);
            if ctx.host().win32.get_drive_type(&path) == DRIVE_CDROM {
                let v = ctx.host().win32.get_volume_information(&path);
                if let Some(v) = v {
                    let (_, b) = c_string(&v.label, LABEL_SIZE as usize);
                    ctx.wr_bytes(label, &b);
                    ctx.wr32(serial, v.serial);
                    ctx.wr32(serial + 4, v.max_component_len);
                    ctx.wr32(serial + 8, v.flags);
                    let (_, b) = c_string(&v.fs_name, FS_NAME_SIZE as usize);
                    ctx.wr_bytes(fs_name, &b);
                    if strnicmp(ctx, label, name, len) == 0 {
                        found = true;
                        ctx.wr8(found_at, 1);
                    }
                }
            }
            if !found {
                drive += 1;
                ctx.wr32(drive_at, drive);
            }
        }
        ctx.host().win32.set_error_mode(mode);
        if found { drive } else { u32::MAX }
    })
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod cd_tests {
    use super::*;
    use crate::port::testing::FlatBackend;

    #[test]
    fn the_disc_is_found_by_its_label() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        ctx.wr_bytes(ROOT_TEMPLATE, b"a:\\\0");
        let name = 0x60_0000;
        ctx.wr_bytes(name, b"rising\0");
        assert_eq!(find_cd_drive(&mut ctx, name), 3);
        ctx.wr_bytes(name, b"other\0");
        assert_eq!(find_cd_drive(&mut ctx, name), u32::MAX);
        ctx.wr8(name, 0);
        assert_eq!(find_cd_drive(&mut ctx, name), u32::MAX);
    }
}

/// Guest `0x474f8c`: frees what a mission loaded: the sprite, projectile, map, player and unit
/// tables and the three tables of the 8 by 5 grid at 0x508f5c, 0x508f64 and 0x508f68 (in that
/// order), then releases the locked blocks.
#[port(0x474f8c, abi = "", check = 0xcce9_a94a, clobbers = "eax, eflags")]
pub fn free_mission(ctx: &mut Ctx) {
    crate::sprites::free_record_ptrs(ctx);
    crate::projectiles::free_table(ctx);
    crate::map::free_507d_ptrs(ctx);
    crate::players::free_players(ctx);
    crate::map::free_fill_and_occupant(ctx);
    crate::sprites::free_remap_tables(ctx);
    crate::map::free_tile_tables(ctx);
    free_map_entries(ctx);
    crate::units::tables::free_tables(ctx);
    crate::misc::util::free_dword_table(ctx);
    for at in [0x508f64, 0x508f68, 0x508f5c] {
        let table = ctx.rd32(at);
        free_table(ctx, table);
    }
    crate::memory::noop_467ef3(ctx);
    release_blocks(ctx);
}

/// Guest `0x41819c`: a jump to [`free_mission`] (the stub the mission-exit code calls).
#[port(0x41819c, abi = "", check = 0x5425_7885, clobbers = "eax, eflags")]
pub fn free_mission_stub(ctx: &mut Ctx) {
    // A jump: no return address of its own.
    __port_entry_free_mission(ctx);
}

/// Guest `0x46c122`: puts a loaded mission's units and buildings back on the map: each of the
/// 800 unit slots that is in use and has its byte at +0x72 set is placed
/// ([`crate::units::lifecycle::place_on_map`]); the list slots of the four clans are set; each
/// of the 1000 buildings that is active is marked on the map and, with a unit in its group,
/// refreshed, then its footprint is painted (highlight 1). `edi` is passed on to the refresh.
#[port(0x46c122, abi = "edi=edi:u32", check = 0x77c3_e570, clobbers = "eax, eflags")]
pub fn restore_map_objects(ctx: &mut Ctx, edi: u32) {
    use crate::buildings::{
        area::paint_footprint, is_active, placement::mark_on_map, roster::has_group_unit, status::refresh,
    };
    use crate::units::{clan_stats::set_list_slots, lifecycle::place_on_map, ops::byte_72, records::in_use};
    // Two saved registers and the return address of the calls.
    ctx.with_stack(0x8, |ctx, _| {
        for i in 0..800u16 {
            if in_use(ctx, i) != 0 && byte_72(ctx, i) & 0xff != 0 {
                place_on_map(ctx, i);
            }
        }
        for clan in 0..4u8 {
            set_list_slots(ctx, clan);
        }
        for i in 0..1000u16 {
            if is_active(ctx, i) == 0 {
                continue;
            }
            mark_on_map(ctx, i as u32, i as u32);
            if has_group_unit(ctx, i) & 0xff != 0 {
                refresh(ctx, i, edi);
            }
            paint_footprint(ctx, i, 1);
        }
    });
}

/// The `ShowCursor` slot of the import table.
const IAT_SHOW_CURSOR: u32 = 0x5232d0;
/// The unported INI loader (`0x474785`): reads the settings of `RISING.INI` (P3-008).
const LOAD_INI_SETTINGS: u32 = 0x474785;
/// The path buffers the start-up fills, each the game directory followed by a file name.
const RISING_INI_PATH: u32 = 0x508f94;
const IA_INI_PATH: u32 = 0x509194;
const TABLEAU_PATH: u32 = 0x509394;
/// The file names (each with its leading backslash) and the CD volume name.
const NAME_RISING_INI: u32 = 0x494d52;
const CD_VOLUME: u32 = 0x494d5e;
const DRIVE_COLON: u32 = 0x494d65;
const NAME_IA_INI: u32 = 0x494d67;
const NAME_TABLEAU: u32 = 0x494d6f;
const NAME_EVENTS_INI: u32 = 0x494d7c;
const NAME_PALETTE: u32 = 0x494d88;
const NAME_PICTURE: u32 = 0x494d96;

/// Copies the string at `src` with its NUL to `dst`, two bytes a step as the original does; the
/// source pointer where it stopped (the NUL when the length is even, one past it when odd).
fn copy_pairs(ctx: &mut Ctx, dst: u32, src: u32) -> u32 {
    let mut i = 0u32;
    loop {
        let a = ctx.rd8(src.wrapping_add(i));
        ctx.wr8(dst.wrapping_add(i), a);
        if a == 0 {
            return src.wrapping_add(i);
        }
        let b = ctx.rd8(src.wrapping_add(i + 1));
        ctx.wr8(dst.wrapping_add(i + 1), b);
        i += 2;
        if b == 0 {
            return src.wrapping_add(i);
        }
    }
}

/// Appends the string at `src` to the one at `dst`; the source pointer where it stopped.
fn append_pairs(ctx: &mut Ctx, dst: u32, src: u32) -> u32 {
    let mut end = dst;
    while ctx.rd8(end) != 0 {
        end = end.wrapping_add(1);
    }
    copy_pairs(ctx, end, src)
}

/// Guest `0x474beb`: the game's start-up for window `hwnd`. Probes the memory, bumps the seed,
/// fills the shake table, hides the system cursor, takes the current directory as the game
/// directory and builds the paths of `RISING.INI`, the CD drive (`X:`, when the disc is found),
/// `Ia.INI`, `Tableau.col` and `EVENTS.INI` from it, then loads the settings, the palette, the
/// screen, the texts and the loading picture (shown at once) and allocates and resets every
/// table of the game. Ends on screen 1 with [`VIEW_OFFSET_BYTE`] 0. Returns 1 in the low byte;
/// the rest of EAX is what the last log entry left there (the log count, in bits 8-15).
#[port(0x474beb, frame = 0x214, abi = "eax=hwnd:u32 -> eax", check = 0xe51a_4d51, clobbers = "eflags")]
pub fn init_game(ctx: &mut Ctx, hwnd: u32) -> u32 {
    use crate::layout::misc::{PALETTE_ARG, RECORD_5C};
    use crate::layout::sprites::{LOG_COUNT, SCREEN_BUFFER};
    use crate::layout::video::VIEW_OFFSET_BYTE;
    use crate::layout::{SCREEN_ID, messages::INI_FILE, multiplayer::GAME_DIR, sound::CD_DRIVE};
    // Five saved registers and two 0x100-byte path buffers.
    ctx.with_stack(0x214, |ctx, base| {
        let (palette_path, picture_path) = (base, base + 0x100);
        memory::probe(ctx);
        crate::rng::bump_seed(ctx, 1);
        video::fill_shake_table(ctx);
        let show_cursor = ctx.rd32(IAT_SHOW_CURSOR);
        ctx.call(show_cursor, crate::port::Regs::default(), &[0]);
        crate::crt::io::getcwd(ctx, GAME_DIR, 0xff);
        copy_pairs(ctx, RISING_INI_PATH, GAME_DIR);
        append_pairs(ctx, RISING_INI_PATH, NAME_RISING_INI);
        let drive = find_cd_drive(ctx, CD_VOLUME);
        if drive != u32::MAX {
            CD_DRIVE.set(ctx, (drive as u8).wrapping_add(0x41));
            ctx.wr8(CD_DRIVE.addr + 1, 0);
            append_pairs(ctx, CD_DRIVE.addr, DRIVE_COLON);
        }
        copy_pairs(ctx, IA_INI_PATH, GAME_DIR);
        append_pairs(ctx, IA_INI_PATH, NAME_IA_INI);
        copy_pairs(ctx, TABLEAU_PATH, GAME_DIR);
        append_pairs(ctx, TABLEAU_PATH, NAME_TABLEAU);
        copy_pairs(ctx, INI_FILE, GAME_DIR);
        let esi = append_pairs(ctx, INI_FILE, NAME_EVENTS_INI);
        let regs = crate::port::Regs { ebx: hwnd, esi, edi: INI_FILE, ..Default::default() };
        ctx.call(LOAD_INI_SETTINGS, regs, &[]);
        crate::sprites::alloc_remap_tables(ctx);
        copy_pairs(ctx, palette_path, GAME_DIR);
        append_pairs(ctx, palette_path, NAME_PALETTE);
        let palette = PALETTE_ARG.get(ctx);
        crate::savegame::load_palette(ctx, palette_path, palette);
        alloc_blocks(ctx, hwnd);
        crate::savegame::load_text_tables(ctx, 0);
        let palette = PALETTE_ARG.get(ctx);
        video::set_palette(ctx, palette);
        let screen = video::lock_back(ctx);
        SCREEN_BUFFER.set(ctx, screen);
        copy_pairs(ctx, picture_path, GAME_DIR);
        // ESI and EDI stay as this append leaves them, up to the AI set-up below.
        let esi = append_pairs(ctx, picture_path, NAME_PICTURE);
        let screen = SCREEN_BUFFER.get(ctx);
        crate::savegame::load_picture(ctx, picture_path, screen);
        let screen = SCREEN_BUFFER.get(ctx);
        video::unlock_back(ctx, screen);
        video::present(ctx, 1);
        let record = crate::savegame::load_block_files(ctx);
        RECORD_5C.set(ctx, record);
        crate::map::set_record_field(ctx, record);
        alloc_map_entries(ctx);
        crate::units::tables::alloc_tables(ctx);
        crate::buildings::reset::reset_all(ctx);
        crate::map::alloc_tile_tables(ctx);
        crate::players::alloc_players(ctx);
        crate::minimap::alloc_buffers(ctx);
        crate::map::alloc_fill_and_occupant(ctx);
        crate::ai::profile::init_defaults(ctx, esi, picture_path);
        crate::projectiles::alloc_table(ctx);
        crate::research::reset_saved(ctx);
        crate::trade::clear_partners(ctx);
        crate::players::init_new_game(ctx);
        crate::sprites::alloc_record_ptrs(ctx);
        crate::savegame::load_tile_image_flags(ctx);
        crate::savegame::load_terrain_image_values(ctx);
        let palette = PALETTE_ARG.get(ctx);
        crate::sprites::scaled_remap_a(ctx, palette, 0x3c);
        let palette = PALETTE_ARG.get(ctx);
        crate::sprites::divided_remap_b(ctx, palette, 0x3c);
        let palette = PALETTE_ARG.get(ctx);
        crate::sprites::nearest_grey_map(ctx, palette);
        let palette = PALETTE_ARG.get(ctx);
        crate::sprites::nearest_inverse_map(ctx, palette);
        let palette = PALETTE_ARG.get(ctx);
        crate::sprites::build_remap_d(ctx, palette);
        crate::sprites::init_tint_tables(ctx);
        // EDX and EBX are still 4 and 0 from the calls above.
        crate::misc::small::log_append(ctx, 3, 4, 0);
        crate::misc::small::log_append(ctx, 5, 7, 0);
        crate::misc::small::log_append(ctx, 8, 0xf, 0);
        VIEW_OFFSET_BYTE.set(ctx, 0);
        SCREEN_ID.set(ctx, 1);
        // The last log entry leaves the new count in AH (the count before it times 3 in AL).
        (LOG_COUNT.get(ctx) as u32) << 8 | 1
    })
}
