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
#[port(0x40f558, abi = "eax=hwnd:u32", check = 0xfe11_76d4, clobbers = "eax, eflags")]
pub fn alloc_blocks(ctx: &mut Ctx, hwnd: u32) {
    let a = memory::alloc_locked(ctx, 0x400);
    BLOCK_A.set(ctx, a);
    let b = memory::alloc_locked(ctx, 0x1770);
    BLOCK_B.set(ctx, b);
    // The original's two saved registers and the return address lie between the frames: the
    // screen code puts its surface description at the same place in the stack.
    ctx.with_stack(0xc, |ctx, _| video::create_screen(ctx, hwnd, 1));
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
#[port(0x418a12, abi = "eax=table:u32", check = 0xd87a_9243, clobbers = "eax, eflags")]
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
        ctx.direct(|ctx| {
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
    free_mission(ctx);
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
    ctx.with_stack(0xc, |ctx, _| {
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
