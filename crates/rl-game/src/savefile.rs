//! The open save file (`0x4e1d1c`) and the helpers that move bytes through it. The guest wrappers
//! at `0x458461` and `0x458476` move one item of `n` bytes (`fread`/`fwrite` with `count = 1`);
//! their ports leave the stack residue of the original's frame, and the Rust helpers ([`read`],
//! [`write`], [`seek`], [`size`]) enter them as the original's callers do.

use crate::crt::stdio;
use crate::layout::map::{
    FOG_MAPS, Footprint, PLANE_PTRS, TILE_AUX_PTR, TILE_CLASS_PTR, TILE_FLAGS_PTR, TILE_IMAGES_PTR,
};
use crate::layout::messages::{MSG_FULL, MSG_READ, MSG_WRITE};
use crate::layout::players::Thefts;
use crate::layout::units::{UNIT_BLOCKS_PTR, Unit, UnitStats, unit};
use crate::port::{Ctx, Mem, port};
use crate::rules::Fix;
use rl_mem::Global;

/// The file handle the save and load code reads and writes; set by the open and close code.
pub const OPEN_FILE: Global<u32> = Global::new(0x4e1d1c);

/// Reads `n` bytes from the open file into `buf` through the guest wrapper ([`read_port`]), as
/// the original's callers do. Returns 1 when all `n` bytes were read, else 0.
pub fn read(ctx: &mut Ctx, buf: u32, n: u32) -> u32 {
    from_rust(ctx, |ctx| read_in(ctx, [None; 2], buf, n))
}

/// Writes `n` bytes from `buf` to the open file through the guest wrapper ([`write_port`]).
/// Returns 1 when all `n` bytes were written, else 0.
pub fn write(ctx: &mut Ctx, buf: u32, n: u32) -> u32 {
    from_rust(ctx, |ctx| write_in(ctx, [None; 2], buf, n))
}

/// `fseek` on the open file through the guest wrapper ([`seek_port`]), as the original's callers
/// do: to `offset` from the start (`whence` 0), the current position (1) or the end (2).
pub fn seek(ctx: &mut Ctx, offset: u32, whence: u8) {
    from_rust(ctx, |ctx| seek_in(ctx, [None; 2], offset, whence));
}

/// The size of the open file through the guest wrapper ([`size_port`]), leaving the position at
/// its start.
pub fn size(ctx: &mut Ctx) -> u32 {
    from_rust(ctx, |ctx| size_in(ctx, [None; 3]))
}

/// Runs `f`, the body of a wrapper port, as a direct call from Rust does: below its
/// return address. A Rust caller holds no guest registers, so the wrapper's bodies are given
/// `None` for the registers it saves and leave those stack slots as they are.
fn from_rust<R>(ctx: &mut Ctx, f: impl FnOnce(&mut Ctx) -> R) -> R {
    ctx.push_call(4, |ctx, _| f(ctx))
}

/// Runs `f` as the guest wrappers call into the CRT: below the wrapper's saved registers (`saved`,
/// in push order) and the return address `ret`, which are written to the stack first (a `None`
/// register is left as it was), as the original leaves them behind.
fn in_wrapper_frame<R>(ctx: &mut Ctx, saved: &[Option<u32>], ret: u32, f: impl FnOnce(&mut Ctx) -> R) -> R {
    let s = ctx.sp();
    for (i, v) in saved.iter().chain([Some(ret)].iter()).enumerate() {
        if let Some(v) = v {
            ctx.wr32(s.wrapping_sub(4 * (i as u32 + 1)), *v);
        }
    }
    // The callee reserves its return address itself.
    ctx.with_stack(4 * saved.len() as u32, |ctx, _| f(ctx))
}

/// Guest `0x458420`: opens the file `path` with `mode` ([`stdio::fopen_plain`]) as the open
/// file. AL is 1 when it opened; the rest of EAX is the handle. Leaves the original's stack
/// residue like [`read_port`].
#[port(0x458420, abi = "eax=path:u32, edx=mode:u32 -> eax", check = 0xad33_5c4a, clobbers = "edx, eflags")]
pub fn open_port(ctx: &mut Ctx, path: u32, mode: u32) -> u32 {
    let f = in_wrapper_frame(ctx, &[], 0x458425, |ctx| stdio::fopen_plain(ctx, path, mode));
    OPEN_FILE.set(ctx, f);
    (f & !0xff) | (f != 0) as u32
}

/// Guest `0x458430`: opens the file `path` with the mode at `0x494888` and closes it again.
/// AL is 1 when it could be opened (the rest of EAX is the close result), 0 otherwise.
#[port(0x458430, frame = 0x4, abi = "eax=path:u32 -> eax", check = 0x5e54_71f8, clobbers = "eflags")]
pub fn exists(ctx: &mut Ctx, path: u32) -> u32 {
    let f = stdio::fopen_plain(ctx, path, 0x494888);
    if f == 0 {
        return 0;
    }
    (stdio::fclose(ctx, f) & !0xff) | 1
}

/// Guest `0x45844c`: closes the open file ([`OPEN_FILE`]) and clears the handle.
#[port(0x45844c, frame = 0x4, abi = "", check = 0x092e_36d6, clobbers = "eax, eflags")]
pub fn close_open(ctx: &mut Ctx) {
    let f = OPEN_FILE.get(ctx);
    stdio::fclose(ctx, f);
    OPEN_FILE.set(ctx, 0);
}

/// Guest `0x45848b`: `fseek` on the open file to `offset` from the start (`whence` 0), the current
/// position (1) or the end (2). Leaves the original's stack residue like [`read_port`].
#[port(
    0x45848b,
    abi = "eax=offset:u32, edx=whence:u8, ebx=ebx:u32, ecx=ecx:u32",
    check = 0xae94_147e,
    clobbers = "eax, edx, eflags"
)]
pub fn seek_port(ctx: &mut Ctx, offset: u32, whence: u8, ebx: u32, ecx: u32) {
    seek_in(ctx, [Some(ebx), Some(ecx)], offset, whence);
}

/// The body of [`seek_port`], with its saved EBX and ECX.
fn seek_in(ctx: &mut Ctx, saved: [Option<u32>; 2], offset: u32, whence: u8) {
    in_wrapper_frame(ctx, &saved, 0x4584a0, |ctx| {
        let f = OPEN_FILE.get(ctx);
        stdio::fseek(ctx, f, offset, whence as u32);
    });
}

/// Guest `0x4584bc`: the size of the open file: seeks to its end, takes the position, and seeks
/// back to the start. Leaves the original's stack residue like [`read_port`].
#[port(0x4584bc, abi = "ebx=ebx:u32, ecx=ecx:u32, edx=edx:u32 -> eax", check = 0x4817_314c, clobbers = "edi, eflags")]
pub fn size_port(ctx: &mut Ctx, ebx: u32, ecx: u32, edx: u32) -> u32 {
    size_in(ctx, [Some(ebx), Some(ecx), Some(edx)])
}

/// The body of [`size_port`], with its saved EBX, ECX and EDX.
fn size_in(ctx: &mut Ctx, saved: [Option<u32>; 3]) -> u32 {
    in_wrapper_frame(ctx, &saved, 0x4584e5, |ctx| {
        let f = OPEN_FILE.get(ctx);
        stdio::fseek(ctx, f, 0, 2);
        let f = OPEN_FILE.get(ctx);
        let size = stdio::ftell(ctx, f);
        let f = OPEN_FILE.get(ctx);
        stdio::fseek(ctx, f, 0, 0);
        size
    })
}

/// Guest `0x458461`: reads `n` bytes from the open file into `buf` ([`read`]), which may be the place of
/// state that a struct owns (a caller of [`read`] sees to that itself, `docs/BRIDGE.md`), leaving the
/// original's stack residue (its saved EBX and ECX and the return address of its call).
#[port(
    0x458461,
    abi = "eax=buf:u32, edx=n:u32, ebx=ebx:u32, ecx=ecx:u32 -> eax",
    check = 0x666a_9f44,
    clobbers = "edx, eflags"
)]
pub fn read_port(ctx: &mut Ctx, buf: u32, n: u32, ebx: u32, ecx: u32) -> u32 {
    ctx.with_memory(|ctx| read_in(ctx, [Some(ebx), Some(ecx)], buf, n))
}

/// The body of [`read_port`], with its saved EBX and ECX.
fn read_in(ctx: &mut Ctx, saved: [Option<u32>; 2], buf: u32, n: u32) -> u32 {
    in_wrapper_frame(ctx, &saved, 0x458473, |ctx| {
        let f = OPEN_FILE.get(ctx);
        stdio::fread(ctx, buf, n, 1, f)
    })
}

/// Guest `0x458476`: writes `n` bytes from `buf` to the open file ([`write`]), leaving the
/// original's stack residue like [`read_port`].
#[port(
    0x458476,
    abi = "eax=buf:u32, edx=n:u32, ebx=ebx:u32, ecx=ecx:u32 -> eax",
    check = 0x666a_9f44,
    clobbers = "edx, eflags"
)]
pub fn write_port(ctx: &mut Ctx, buf: u32, n: u32, ebx: u32, ecx: u32) -> u32 {
    ctx.with_memory(|ctx| write_in(ctx, [Some(ebx), Some(ecx)], buf, n))
}

/// The body of [`write_port`], with its saved EBX and ECX.
fn write_in(ctx: &mut Ctx, saved: [Option<u32>; 2], buf: u32, n: u32) -> u32 {
    if ctx.capture(buf, n) {
        return 1;
    }
    in_wrapper_frame(ctx, &saved, 0x458488, |ctx| {
        let f = OPEN_FILE.get(ctx);
        stdio::fwrite(ctx, buf, n, 1, f)
    })
}

/// Guest `0x4584a3`: reads a line of at most `n - 1` bytes (`n` is a word) from the open file
/// into `buf`. AL is 1 when a line was read, 0 at the end; the rest of EAX is what `fgets`
/// returned.
#[port(0x4584a3, abi = "eax=buf:u32, edx=n:u32, ebx=ebx:u32 -> eax", check = 0x60ce_10e6, clobbers = "edx, eflags")]
pub fn read_line(ctx: &mut Ctx, buf: u32, n: u32, ebx: u32) -> u32 {
    let f = OPEN_FILE.get(ctx);
    let r = in_wrapper_frame(ctx, &[Some(ebx)], 0x4584b5, |ctx| stdio::fgets(ctx, buf, n & 0xffff, f));
    (r & !0xff) | (r != 0) as u32
}

/// The message queue records (256 of 0x206 bytes, [`crate::layout::messages::Message`]).
const MESSAGES: u32 = 0x4e7754;
const MESSAGES_BYTES: u32 = 0x20600;

/// Guest `0x469e30`: writes the message read index, the write index, the full flag and the
/// message records to the open file.
#[port(0x469e30, frame = 0x4, abi = "", check = 0xf8da_2fd3, clobbers = "eax, eflags")]
pub fn write_messages(ctx: &mut Ctx) {
    write(ctx, MSG_READ.addr, 2);
    write(ctx, MSG_WRITE.addr, 2);
    write(ctx, MSG_FULL.addr, 1);
    write(ctx, MESSAGES, MESSAGES_BYTES);
}

/// Guest `0x469e6f`: reads what [`write_messages`] wrote.
#[port(0x469e6f, frame = 0x4, abi = "", check = 0xf8da_2fd3, clobbers = "eax, eflags")]
pub fn read_messages(ctx: &mut Ctx) {
    read(ctx, MSG_READ.addr, 2);
    read(ctx, MSG_WRITE.addr, 2);
    read(ctx, MSG_FULL.addr, 1);
    read(ctx, MESSAGES, MESSAGES_BYTES);
}

/// The three mini-map buffers (0x4000 bytes each) at `0x507d5c`, `0x507d60` and `0x507d64`.
const MINIMAP_BUFFERS: [u32; 3] = [0x507d5c, 0x507d60, 0x507d64];

/// The map planes of the save: per round of four, the plane, the fog map and the plane 8 to 11
/// (0x10000 bytes each), then the images (0x20000), the class, aux and flag tables (0x10000
/// each), the three mini-map buffers and the 0x50 bytes of footprint anchors. `io` is
/// [`write`] or [`read`].
fn map_tables(ctx: &mut Ctx, io: fn(&mut Ctx, u32, u32) -> u32) {
    for k in 0..4 {
        let p = PLANE_PTRS.get(ctx, k);
        io(ctx, p, 0x10000);
        let p = FOG_MAPS.get(ctx, k);
        io(ctx, p, 0x10000);
        let p = PLANE_PTRS.get(ctx, 8 + k);
        io(ctx, p, 0x10000);
    }
    let p = TILE_IMAGES_PTR.get(ctx);
    io(ctx, p, 0x20000);
    let p = TILE_CLASS_PTR.get(ctx);
    io(ctx, p, 0x10000);
    let p = TILE_AUX_PTR.get(ctx);
    io(ctx, p, 0x10000);
    let p = TILE_FLAGS_PTR.get(ctx);
    io(ctx, p, 0x10000);
    for buf in MINIMAP_BUFFERS {
        let p = ctx.rd32(buf);
        io(ctx, p, 0x4000);
    }
    io(ctx, Footprint::BASE, 0x50);
}

/// Guest `0x46ab45`: writes the map planes and tables to the open file ([`map_tables`]).
#[port(0x46ab45, frame = 0x10, abi = "", check = 0x2ff8_3ba8, clobbers = "eax, eflags")]
pub fn write_map(ctx: &mut Ctx) {
    map_tables(ctx, write);
}

/// Guest `0x46ac02`: reads what [`write_map`] wrote.
#[port(0x46ac02, frame = 0x10, abi = "", check = 0x2ff8_3ba8, clobbers = "eax, eflags")]
pub fn read_map(ctx: &mut Ctx) {
    map_tables(ctx, read);
}

/// Unit slots (0x320 of them, [`crate::layout::units::Unit`]) and the blocks behind
/// [`UNIT_BLOCKS_PTR`] (0x200 bytes each).
const UNIT_SLOTS: u32 = 0x320;
const UNIT_BLOCK_BYTES: u32 = 0x200;

/// Guest `0x46b01e`: loads the units from the open file. Clears the unit lists
/// ([`crate::lists::clear_lens`]) and sets the four [`Thefts`] bytes to 0x32. Then reads
/// the record count and the record size (words), and for each record its slot (a word) and
/// `size` bytes into that slot of the unit table, clearing the list flag (+0xbd), +0x110 and
/// setting +0x104 to -1. Finally reads the 0x320 blocks of 0x200 bytes.
#[port(0x46b01e, frame = 0x18, abi = "", check = 0x9266_26e2, clobbers = "eax, eflags")]
pub fn read_units(ctx: &mut Ctx) {
    crate::lists::clear_lens(ctx);
    for i in 0..4 {
        Thefts::at(i).set_left(ctx, 0x32);
    }
    ctx.with_stack(0xc, |ctx, esp| {
        read(ctx, esp + 4, 2);
        read(ctx, esp + 8, 2);
        // The host's file calls know only addresses, so all of it is one `with_memory`: one per unit takes too long.
        ctx.with_memory(|ctx| {
            let mut n: u16 = 0;
            while n < ctx.rd16(esp + 4) {
                read(ctx, esp, 2);
                let u = Unit::at(ctx.rd16(esp) as u32);
                let (at, size) = (u.address(ctx), ctx.rd16(esp + 8) as u32);
                read(ctx, at, size);
                u.reset_loaded_in_memory(ctx);
                n = n.wrapping_add(1);
            }
        });
    });
    for i in 0..UNIT_SLOTS {
        let block = ctx.rd32(UNIT_BLOCKS_PTR.get(ctx).wrapping_add(i * 4));
        read(ctx, block, UNIT_BLOCK_BYTES);
    }
}

/// Guest `0x46acbf`: loads the units like [`read_units`] but with the per-unit tail of the saved
/// game: the same list clearing and [`Thefts`] setting, then per record its slot (a word),
/// the first 0x8c bytes into the slot, a jump of 0x200 bytes ahead in the file, and the rest
/// (record size less 0x28c bytes) after the first 0x8c of the slot; the list flag (+0xbd) of the
/// slot numbered by the loop count (not the slot read, except with fix C35) is cleared. A slot in use is then
/// re-initialised ([`crate::units::init::init_fields`]) and gets: the word at +0x9a = 100, the
/// bytes at +0xbb and +0xb0 and the word at +0x102 from its type's stats, +0xbc = 0xff, the bytes
/// at +0xf5 to +0xf8 and +0xdc cleared, the channel (+0x104) and the dword at +0x10c -1, the
/// dword at +0x110 0, +0x72 cleared in state 0xe, +0xda 10 for type 4 and 0 for types 0xe and
/// 0x10, owner 0 for type 0x10, and owner 4 for the types that [`crate::units::kinds::class_14_18`]
/// accepts.
#[port(0x46acbf, abi = "", check = 0x2d65_87e3, clobbers = "eax, eflags")]
pub fn read_units_resetting(ctx: &mut Ctx) {
    // Three saved registers and 0xc bytes of locals.
    ctx.with_stack(0x18, |ctx, esp| {
        // A call from here pushes its return address below the locals.
        crate::lists::clear_lens(ctx);
        for i in 0..4 {
            Thefts::at(i).set_left(ctx, 0x32);
        }
        read(ctx, esp + 4, 2);
        read(ctx, esp, 2);
        // First all the records, in one `with_memory` for the file calls, then what is set in each, in the structs. The
        // original does both unit by unit; nothing that is set depends on another unit.
        let slots = ctx.with_memory(|ctx| {
            let mut slots = Vec::new();
            let mut n: u16 = 0;
            while n < ctx.rd16(esp + 4) {
                read(ctx, esp + 8, 2);
                let slot = ctx.rd16(esp + 8);
                let at = Unit::at(slot as u32).address(ctx);
                read(ctx, at, 0x8c);
                seek(ctx, 0x200, 1);
                let size = ctx.rd16(esp) as u32;
                read(ctx, at.wrapping_add(0x8c), size.wrapping_sub(0x28c));
                let cleared = if ctx.rules().has(Fix::C35) { slot } else { n };
                Unit::at(cleared as u32).clear_list_flag_in_memory(ctx);
                slots.push(slot);
                n = n.wrapping_add(1);
            }
            slots
        });
        for slot in slots {
            if crate::units::records::in_use(ctx, slot) != 0 {
                crate::units::init::init_fields(ctx, slot);
                let u = unit(ctx, slot as u32);
                let stats = UnitStats::at(u.kind(ctx) as u32);
                u.set_health(ctx, 100);
                let v = stats.radius_low(ctx);
                u.set_range(ctx, v);
                let v = stats.range_sq_low(ctx);
                u.set_reach_sq(ctx, v);
                u.set_filter_byte(ctx, 0xff);
                u.set_sight_bonus(ctx, 0);
                u.set_damage_bonus(ctx, 0);
                u.set_hunger_bonus(ctx, 0);
                u.set_armour_bonus(ctx, 0);
                u.set_flags_dc(ctx, 0);
                u.set_sound(ctx, 0xffff_ffff);
                u.set_squad(ctx, 0xffff_ffff);
                u.set_attack_tick(ctx, 0);
                if u.state(ctx) == 0xe {
                    u.set_on_map(ctx, 0);
                }
                let v = stats.reload(ctx);
                u.set_reload_ticks(ctx, v);
                let kind = u.kind(ctx);
                if kind == 4 {
                    u.set_byte_da(ctx, 10);
                }
                if kind == 0x10 || kind == 0xe {
                    u.set_byte_da(ctx, 0);
                }
                if kind == 0x10 {
                    u.set_owner(ctx, 0);
                }
                let k = crate::units::kind(ctx, slot).0 & 0xff;
                if crate::units::kinds::class_14_18(ctx, k as u8) != 0 {
                    u.set_owner(ctx, 4);
                }
            }
        }
    });
}

/// Guest `0x43e2a3`: reads the map state of a saved game: the tile occupant table (0x20000 bytes),
/// skipping 0x20000 more bytes of the file when `flag` is 0, the fill table (0x10000), the two
/// 0x100-byte tables at `0x4e1570` and `0x4e1670`, the route flags (`0x4e0f34`, `0x4e0f35`), the
/// selected unit (a word at `0x496304`), the selection flags (`0x4e0f36`, `0x4e0f37`), the route
/// done flag (`0x496302`), the selected unit again, the route start and destination (words) and
/// target (a dword).
#[port(0x43e2a3, frame = 0x8, abi = "eax=flag:u32", check = 0x0460_082c, clobbers = "eax, eflags")]
pub fn read_route_state(ctx: &mut Ctx, flag: u32) {
    let p = ctx.rd32(0x4e0f38);
    read(ctx, p, 0x20000);
    if flag == 0 {
        seek(ctx, 0x20000, 1);
    }
    let p = ctx.rd32(0x4e156c);
    read(ctx, p, 0x10000);
    for (buf, n) in [
        (0x4e1570u32, 0x100u32),
        (0x4e1670, 0x100),
        (0x4e0f34, 1),
        (0x4e0f35, 1),
        (0x496304, 2),
        (0x4e0f36, 1),
        (0x4e0f37, 1),
        (0x496302, 1),
        (0x496304, 2),
        (0x4e0f44, 2),
        (0x4e0f46, 2),
        (0x4e0f4a, 4),
    ] {
        read(ctx, buf, n);
    }
}

/// Guest `0x46b119`: writes the units to the open file: the number of slots in use
/// ([`crate::units::records::in_use`]), the record size (0x114), then the slot and record of
/// each slot in use, then the 0x320 blocks of 0x200 bytes. The mirror of [`read_units`].
#[port(0x46b119, frame = 0x1c, abi = "", check = 0x3757_0459, clobbers = "eax, eflags")]
pub fn write_units(ctx: &mut Ctx) {
    ctx.with_stack(0x1c, |ctx, esp| {
        // The file calls need the records in memory, `in_use` in the structs.
        let used: Vec<u32> = (0..UNIT_SLOTS).filter(|&i| crate::units::records::in_use(ctx, i as u16) != 0).collect();
        ctx.wr32(esp + 4, used.len() as u32);
        write(ctx, esp + 4, 2);
        ctx.wr32(esp, 0x114);
        write(ctx, esp, 2);
        ctx.with_memory(|ctx| {
            for i in used {
                ctx.wr32(esp + 8, i);
                write(ctx, esp + 8, 2);
                let (at, size) = (Unit::at(i).address(ctx), ctx.rd16(esp) as u32);
                write(ctx, at, size);
            }
        });
    });
    for i in 0..UNIT_SLOTS {
        let block = ctx.rd32(UNIT_BLOCKS_PTR.get(ctx).wrapping_add(i * 4));
        write(ctx, block, UNIT_BLOCK_BYTES);
    }
}

#[cfg(test)]
pub(crate) mod file_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::port::testing::FlatBackend;

    /// The routine runtime a stream call needs (the lock routines and the error record are the
    /// bare `ret` of the guest) and an open file that allows neither reading nor writing: every
    /// transfer is refused and sets the stream's error flag.
    fn refusing_file(ctx: &mut Ctx) -> u32 {
        const F: u32 = 0x54_0000;
        for p in [0x0049_90d0u32, 0x0049_90d4, 0x0049_90e0, 0x0049_90e4] {
            ctx.wr32(p, 0x0048_e7cc);
        }
        ctx.wr32(0x0049_90cc, 0x0048_e7c7);
        ctx.wr32(0x0052_2244, 0x56_0000);
        OPEN_FILE.set(ctx, F);
        ctx.wr8(F + 8, 0);
        F
    }

    #[test]
    fn every_section_goes_through_the_open_file() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        let f = refusing_file(&mut ctx);
        let flags = |ctx: &Ctx| ctx.rd8(f + 0xc);
        let clear = |ctx: &mut Ctx| ctx.wr8(f + 0xc, 0);
        UNIT_BLOCKS_PTR.set(&mut ctx, 0x4f_0000);
        let sections: [fn(&mut Ctx); 6] = [write_messages, read_messages, write_map, read_map, write_units, read_units];
        for section in sections {
            clear(&mut ctx);
            section(&mut ctx);
            assert_ne!(flags(&ctx) & 0x20, 0);
        }
    }

    #[test]
    fn the_wrapper_frame_holds_the_saved_registers_and_return_address() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        let sp = ctx.sp();
        let inner = in_wrapper_frame(&mut ctx, &[Some(0x11), Some(0x22)], 0x458473, |ctx| ctx.sp());
        // The callee reserves the return address slot itself.
        assert_eq!(inner, sp - 8);
        assert_eq!((ctx.rd32(sp - 4), ctx.rd32(sp - 8), ctx.rd32(sp - 12)), (0x11, 0x22, 0x458473));
        assert_eq!(ctx.sp(), sp);
    }

    #[test]
    fn a_rust_caller_leaves_the_saved_register_slots() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        let sp = ctx.sp();
        ctx.wr32(sp - 4, 0x33);
        ctx.wr32(sp - 8, 0x44);
        let inner = in_wrapper_frame(&mut ctx, &[None, None], 0x458473, |ctx| ctx.sp());
        assert_eq!(inner, sp - 8);
        assert_eq!((ctx.rd32(sp - 4), ctx.rd32(sp - 8), ctx.rd32(sp - 12)), (0x33, 0x44, 0x458473));
    }
}
