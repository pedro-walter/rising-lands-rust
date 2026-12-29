//! Tests of [`super`]: the parts of a saved game that are written and read here, on a file kept in
//! memory ([`record`], [`play`]), and the open file itself, on a disk of its own ([`Disk`]).

use super::*;
use crate::ai::saveload_tests::{bytes_at, play, record, scribble, words};
use crate::ai::test_world::SCRATCH;
use crate::layout::map::{FILL_MAP_PTR, REGION_IDENTITY, REGION_ONES, TILE_OCCUPANT_PTR};
use crate::layout::units::{
    SELECTED_UNIT, SELECTION_FLAG_A, SELECTION_FLAG_B, Unit, UnitList, UnitRecord, UnitStats, unit,
};
use crate::minimap::{BUF_LAYER_B, BUF_LAYER_C, BUF_SHOWN};
use crate::port::Regs;
use crate::port::testing::FlatBackend;
use crate::units::test_world::world;
use std::path::PathBuf;

/// The game's drives in a directory of their own, gone with this value: `C:\RISING` (the current
/// directory) and `D:\` are both `dir`.
pub struct Disk {
    pub dir: PathBuf,
    pub b: FlatBackend,
}

impl Disk {
    /// The disk of test `tag` for `b`, with a C runtime that can open files.
    pub fn new(tag: &str, b: FlatBackend) -> Disk {
        let dir = std::env::temp_dir().join(format!("rl-disk-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut b = b.with_files(&dir);
        let mut ctx = b.ctx();
        crate::crt::stdio::tests::runtime(&mut ctx);
        crate::crt::heap::tests::enable(&mut ctx);
        ctx.wr32(crate::crt::stdio::CLOSE_HOOK, 0x48_e7cc);
        Disk { dir, b }
    }

    pub fn put(&self, name: &str, bytes: &[u8]) {
        std::fs::write(self.dir.join(name), bytes).unwrap();
    }

    pub fn get(&self, name: &str) -> Vec<u8> {
        std::fs::read(self.dir.join(name)).unwrap()
    }
}

impl Drop for Disk {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

pub fn put_str(ctx: &mut Ctx, at: u32, s: &str) {
    ctx.wr_bytes(at, s.as_bytes());
    ctx.wr8(at + s.len() as u32, 0);
}

/// Whether every file opened was closed again.
pub fn all_closed(ctx: &Ctx) -> bool {
    ctx.rd32(stdio::STREAMS) == 0
}

const PATH: u32 = SCRATCH;
const MODE: u32 = SCRATCH + 0x40;
const BUF: u32 = SCRATCH + 0x100;

#[test]
fn the_open_file_is_read_measured_and_closed() {
    let mut d = Disk::new("open", FlatBackend::default());
    d.put("GAME.SAV", b"0123456789");
    let mut ctx = d.b.ctx();
    let c = &mut ctx;
    put_str(c, PATH, "GAME.SAV");
    put_str(c, MODE, "rb");
    let r = open_port(c, PATH, MODE);
    let f = OPEN_FILE.get(c);
    assert_ne!(f, 0);
    assert_eq!(r, (f & !0xff) | 1);
    let sp = c.sp();
    assert_eq!(read_port(c, BUF, 4, 0x11, 0x22), 1);
    assert_eq!((c.rd32(sp - 8), c.rd32(sp - 12)), (0x11, 0x22), "the registers it saved");
    assert_eq!(bytes_at(c, BUF, 5), b"0123\0");
    // From here, from the start, and the size, which goes back to the start.
    seek_port(c, 3, 1, 0x33, 0x44);
    assert_eq!((c.rd32(sp - 8), c.rd32(sp - 12)), (0x33, 0x44));
    read(c, BUF, 1);
    assert_eq!(c.rd8(BUF), b'7');
    seek(c, 2, 0);
    read(c, BUF, 1);
    assert_eq!(c.rd8(BUF), b'2');
    assert_eq!(size(c), 10);
    assert_eq!(read(c, BUF, 2), 1);
    assert_eq!(bytes_at(c, BUF, 2), b"01");
    assert_eq!(size_port(c, 0x55, 0x66, 0x77), 10);
    assert_eq!([8, 12, 16].map(|o| c.rd32(sp - o)), [0x55, 0x66, 0x77]);
    // An item that is cut short does not count.
    assert_eq!(read(c, BUF, 11), 0);
    seek(c, u32::MAX, 2);
    read(c, BUF, 1);
    assert_eq!(c.rd8(BUF), b'9');
    close_open(c);
    assert_eq!((OPEN_FILE.get(c), all_closed(c)), (0, true));
}

#[test]
fn a_file_that_is_not_there_does_not_open() {
    let mut d = Disk::new("missing", FlatBackend::default());
    d.put("HERE", b"");
    let mut ctx = d.b.ctx();
    let c = &mut ctx;
    put_str(c, MODE, "rb");
    put_str(c, 0x494888, "rb");
    put_str(c, PATH, "GONE");
    assert_eq!((open_port(c, PATH, MODE), OPEN_FILE.get(c)), (0, 0));
    assert_eq!(exists(c, PATH), 0);
    put_str(c, PATH, "HERE");
    assert_eq!(exists(c, PATH), 1);
    assert_eq!((OPEN_FILE.get(c), all_closed(c)), (0, true), "the probe is not the open file");
}

#[test]
fn what_is_written_is_in_the_file_once_it_is_closed() {
    let mut d = Disk::new("write", FlatBackend::default());
    let mut ctx = d.b.ctx();
    let c = &mut ctx;
    put_str(c, PATH, "NEW.SAV");
    put_str(c, MODE, "wb");
    assert_eq!(open_port(c, PATH, MODE) & 0xff, 1);
    c.wr_bytes(BUF, b"ab\ncd");
    let sp = c.sp();
    assert_eq!(write_port(c, BUF, 3, 0x11, 0x22), 1);
    assert_eq!((c.rd32(sp - 8), c.rd32(sp - 12)), (0x11, 0x22));
    assert_eq!(write(c, BUF + 3, 2), 1);
    close_open(c);
    assert_eq!(d.get("NEW.SAV"), b"ab\ncd");
}

#[test]
fn a_line_is_read_up_to_its_end_or_the_room_there_is() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    play(&mut ctx, b"one\nlong", |c| {
        // Only the low word of the size counts.
        assert_eq!(read_line(c, BUF, 0x7_0010, 0), (BUF & !0xff) | 1);
        assert_eq!(c.host_cstr(BUF), "one\n");
        assert_eq!(read_line(c, BUF, 5, 0) & 0xff, 1);
        assert_eq!(c.host_cstr(BUF), "long");
    });
}

#[test]
fn a_line_after_the_last_is_none() {
    let mut d = Disk::new("line", FlatBackend::default());
    d.put("TEXT", b"end\nlast");
    let mut ctx = d.b.ctx();
    let c = &mut ctx;
    put_str(c, PATH, "TEXT");
    put_str(c, MODE, "rb");
    open_port(c, PATH, MODE);
    read_line(c, BUF, 0x10, 0);
    assert_eq!(read_line(c, BUF, 0x10, 0) & 0xff, 1);
    assert_eq!(c.host_cstr(BUF), "last", "it needs no line feed");
    assert_eq!(read_line(c, BUF, 0x10, 0), 0);
    close_open(c);
}

/// Fills the blocks (address, length), and the byte after each, with bytes that differ from place
/// to place; what the blocks hold, one after the other.
pub fn fill(ctx: &mut Ctx, blocks: &[(u32, u32)]) -> Vec<u8> {
    blocks.iter().for_each(|&(at, n)| scribble(ctx, at, n));
    joined(ctx, blocks)
}

pub fn joined(ctx: &Ctx, blocks: &[(u32, u32)]) -> Vec<u8> {
    blocks.iter().flat_map(|&(at, n)| bytes_at(ctx, at, n)).collect()
}

#[test]
fn the_messages_are_saved_after_their_three_marks() {
    let blocks = [(MSG_READ.addr, 2), (MSG_WRITE.addr, 2), (MSG_FULL.addr, 1), (MESSAGES, 256 * 0x206)];
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    let want = fill(&mut ctx, &blocks);
    let file = record(&mut ctx, write_messages);
    assert!(file == want);
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    play(&mut ctx, &file, read_messages);
    assert!(joined(&ctx, &blocks) == want);
}

/// The planes and tables of the map in the order of the file, as (address, length).
pub fn map_blocks(ctx: &Ctx) -> Vec<(u32, u32)> {
    let mut all = vec![];
    for clan in 0..4 {
        for plane in [clan, 4 + clan, 8 + clan] {
            all.push((PLANE_PTRS.get(ctx, plane), 0x1_0000));
        }
    }
    all.push((TILE_IMAGES_PTR.get(ctx), 0x2_0000));
    for ptr in [TILE_CLASS_PTR, TILE_AUX_PTR, TILE_FLAGS_PTR] {
        all.push((ptr.get(ctx), 0x1_0000));
    }
    for buf in [BUF_SHOWN, BUF_LAYER_B, BUF_LAYER_C] {
        all.push((ctx.rd32(buf), 0x4000));
    }
    all.push((Footprint::BASE, 20 * Footprint::STRIDE));
    all
}

#[test]
fn the_map_is_saved_plane_by_plane() {
    let mut b = world();
    let mut ctx = b.ctx();
    let blocks = map_blocks(&ctx);
    let want = fill(&mut ctx, &blocks);
    let file = record(&mut ctx, write_map);
    assert_eq!(file.len(), 12 * 0x1_0000 + 0x2_0000 + 3 * 0x1_0000 + 3 * 0x4000 + 0x50);
    assert!(file == want);
    let mut b = world();
    let mut ctx = b.ctx();
    play(&mut ctx, &file, read_map);
    assert!(joined(&ctx, &blocks) == want);
}

/// Memory for the walking paths of all 800 units.
const PATHS: u32 = 0xcc_0000;

/// Gives every unit a path block of its own.
pub fn path_blocks(ctx: &mut Ctx) {
    for i in 0..UNIT_SLOTS {
        ctx.wr32(UNIT_BLOCKS_PTR.get(ctx) + i * 4, PATHS + i * UNIT_BLOCK_BYTES);
    }
}

/// [`world`] with a path block for each unit.
fn units_world() -> FlatBackend {
    let mut b = world();
    path_blocks(&mut b.ctx());
    b
}

#[test]
fn only_units_in_use_are_saved_but_the_paths_of_all() {
    let mut b = units_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    let used = [0u16, 5, 799];
    let mut want = words(&[3, 0x114]);
    for slot in used {
        let u = unit(c, slot as u32);
        u.set_bytes(c, &scribbled(slot as u32));
        // Dead ones (4) count too.
        u.set_state(c, if slot == 5 { 4 } else { 7 });
        want.extend(words(&[slot]));
        want.extend(u.bytes(c));
    }
    scribble(c, PATHS, 800 * 0x200);
    let paths = bytes_at(c, PATHS, 800 * 0x200);
    want.extend(&paths);
    let file = record(c, write_units);
    assert!(file == want);

    let before = used.map(|slot| unit(c, slot as u32).bytes(c));
    let mut b = units_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    UnitList::at(3).set_len(c, 7);
    play(c, &file, read_units);
    for (slot, mut want) in used.into_iter().zip(before) {
        // Not on a list, no sound, no attack.
        want[0xbd] = 0;
        want[0x104..0x108].fill(0xff);
        want[0x110..0x114].fill(0);
        assert_eq!(unit(c, slot as u32).bytes(c), want, "unit {slot}");
    }
    assert_eq!([1, 4, 6, 798].map(|i| unit(c, i).state(c)), [0; 4]);
    assert!(bytes_at(c, PATHS, 800 * 0x200) == paths);
    assert_eq!(UnitList::at(3).len(c), 0);
    assert_eq!([0, 1, 2, 3].map(|i| Thefts::at(i).left(c)), [0x32; 4]);
}

#[test]
fn shorter_unit_records_leave_the_rest_alone() {
    let mut b = units_world();
    let mut ctx = b.ctx();
    let u = unit(&ctx, 9);
    u.set_rations(&mut ctx, 0x1234);
    let file = [words(&[1, 4, 9]), vec![2, 3, 7, 0], vec![0; 800 * 0x200]].concat();
    play(&mut ctx, &file, read_units);
    assert_eq!((u.owner(&ctx), u.kind(&ctx), u.state(&ctx), u.rations(&ctx)), (2, 3, 7, 0x1234));
}

/// The bytes of a unit, those of another `n` different.
fn scribbled(n: u32) -> [u8; Unit::STRIDE as usize] {
    std::array::from_fn(|i| ((n * Unit::STRIDE + i as u32).wrapping_mul(0x9e37_79b1) >> 24) as u8)
}

/// The record of a unit in a map file, of 0x320 bytes: [`Unit`] with a hole of 0x200 at +0x8c.
fn map_unit(slot: u16, owner: u8, kind: u8, state: u8) -> Vec<u8> {
    let mut u = UnitRecord::from_bytes(&scribbled(0));
    (u.owner, u.kind, u.state) = (owner, kind, state);
    let all = u.to_bytes();
    [words(&[slot]), all[..0x8c].to_vec(), vec![0xee; 0x200], all[0x8c..].to_vec()].concat()
}

#[test]
fn the_units_of_a_map_start_afresh() {
    let mut b = units_world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    for kind in 0..UnitStats::COUNT {
        let s = UnitStats::at(kind);
        s.set_radius(c, 0x100 + kind as u16);
        s.set_range_sq(c, 0x140 + kind as u16);
        s.set_reload(c, 0x1080 + kind as u16);
    }
    UnitList::at(0).set_len(c, 7);
    // What the clan has learned for type 4 does not count for the units of a map.
    crate::clan_tables::set_field(c, 1, 0xc, 4, 5);
    // Slot, type and state of each, and what becomes of its owner (1) and of +0xda.
    let all = [
        (3u16, 0u8, 7u8, 1u8, 1u8),
        (10, 4, 0xe, 1, 10),
        (11, 0xe, 7, 1, 0),
        (12, 0x10, 7, 0, 0),
        (13, 0x13, 7, 1, 1),
        (14, 0x14, 7, 4, 1),
        (15, 0x18, 7, 4, 1),
        (799, 0x19, 7, 1, 1),
    ];
    let mut file = words(&[all.len() as u16 + 1, 0x314]);
    for (slot, kind, state, ..) in all {
        file.extend(map_unit(slot, 1, kind, state));
    }
    // A free slot is only read.
    file.extend(map_unit(20, 1, 0x10, 0));
    // The list flags that are cleared are those of the first slots, one per unit in the file.
    for slot in 0..10 {
        unit(c, slot).set_list_flag(c, 9);
    }
    play(c, &file, read_units_resetting);
    let source = UnitRecord::from_bytes(&scribbled(0));
    for (slot, kind, state, owner, da) in all {
        let u = unit(c, slot as u32);
        let k = kind as u16;
        assert_eq!((u.owner(c), u.kind(c), u.state(c), u.byte_da(c)), (owner, kind, state, da), "unit {slot}");
        assert_eq!((u.range(c), u.reach_sq(c), u.reload_ticks(c)), (kind, 0x40 + kind, 0x1080 + k));
        assert_eq!((u.health(c), u.filter_byte(c)), (100, 0xff));
        let bonuses = [u.sight_bonus(c), u.armour_bonus(c), u.damage_bonus(c), u.hunger_bonus(c), u.flags_dc(c)];
        assert_eq!(bonuses, [0; 5]);
        assert_eq!((u.sound(c), u.squad(c), u.attack_tick(c)), (u32::MAX, u32::MAX, 0));
        // Only one that is being carried (state 0xe) is off the map.
        assert_eq!(u.on_map(c), if state == 0xe { 0 } else { source.on_map });
        // From both sides of the hole.
        assert_eq!((u.tile(c), u.order(c)), (source.tile, source.order));
    }
    let free = unit(c, 20);
    let mut want = scribbled(0);
    want[..3].copy_from_slice(&[1, 0x10, 0]);
    assert_eq!(free.bytes(c), want);
    // Nine units in the file, so nine flags (the original counts where it means the slot).
    let flags: Vec<u8> = (0..10).map(|i| unit(c, i).list_flag(c)).collect();
    assert_eq!(flags, [0, 0, 0, 0, 0, 0, 0, 0, 0, 9]);
    assert_ne!(unit(c, 10).list_flag(c), 0, "its own flag is that of the file");
    assert_eq!(UnitList::at(0).len(c), 0);
    assert_eq!([0, 1, 2, 3].map(|i| Thefts::at(i).left(c)), [0x32; 4]);
}

#[test]
fn c35_every_unit_of_a_map_starts_on_no_list() {
    let mut b = units_world();
    b.rules = crate::rules::Rules::from(crate::rules::Profile::Fixed);
    let mut ctx = b.ctx();
    let c = &mut ctx;
    let slots = [3u16, 0, 799];
    let mut file = words(&[3, 0x314]);
    for slot in slots {
        file.extend(map_unit(slot, 1, 0, 7));
    }
    assert_ne!(UnitRecord::from_bytes(&scribbled(0)).list_flag, 0, "the file says they are on one");
    unit(c, 1).set_list_flag(c, 9);
    play(c, &file, read_units_resetting);
    assert_eq!(slots.map(|slot| unit(c, slot as u32).list_flag(c)), [0; 3]);
    assert_eq!(unit(c, 1).list_flag(c), 9, "not in the file");
}

/// The tables of the routes in the order of the file, without the marks behind them.
pub fn route_blocks(ctx: &Ctx) -> [(u32, u32); 4] {
    [
        (TILE_OCCUPANT_PTR.get(ctx), 0x2_0000),
        (FILL_MAP_PTR.get(ctx), 0x1_0000),
        (REGION_IDENTITY.addr, 0x100),
        (REGION_ONES, 0x100),
    ]
}

#[test]
fn the_routes_come_back_as_they_were_saved() {
    use crate::units::request::ROUTE_TARGET;
    use crate::units::route::{NO_BUILDING_TARGET, NO_UNIT_TARGET, ROUTE_DEST, ROUTE_DONE, ROUTE_START, save_state};
    let mut b = world();
    let mut ctx = b.ctx();
    let c = &mut ctx;
    let blocks = route_blocks(c);
    let want = fill(c, &blocks);
    NO_UNIT_TARGET.set(c, 1);
    NO_BUILDING_TARGET.set(c, 2);
    SELECTED_UNIT.set(c, 0x0403);
    SELECTION_FLAG_A.set(c, 5);
    SELECTION_FLAG_B.set(c, 6);
    ROUTE_DONE.set(c, 7);
    ROUTE_START.set(c, 0x0908);
    ROUTE_DEST.set(c, 0x0b0a);
    c.wr32(ROUTE_TARGET.addr, 0x0f0e_0d0c);
    let file = record(c, save_state);
    let marks = [1, 2, 3, 4, 5, 6, 7, 3, 4, 8, 9, 0xa, 0xb, 0xc, 0xd, 0xe, 0xf];
    assert!(file == [&want[..], &marks].concat());

    // A file of version 0 has another table of the size of the first behind it.
    let old = [&want[..0x2_0000], &vec![0xee; 0x2_0000], &want[0x2_0000..], &marks].concat();
    for (version, file) in [(1, &file), (6, &file), (0, &old)] {
        let mut b = world();
        let mut ctx = b.ctx();
        let c = &mut ctx;
        play(c, file, |c| read_route_state(c, version));
        assert!(joined(c, &blocks) == want, "version {version}");
        assert!(record(c, save_state)[want.len()..] == marks);
    }
}

#[test]
fn the_wrappers_answer_at_their_addresses() {
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    play(&mut ctx, b"abc", |c| {
        let r = c.call(0x458461, Regs { eax: BUF, edx: 3, ..Regs::default() }, &[]);
        assert_eq!((r.eax, bytes_at(c, BUF, 4)), (1, b"abc\0".to_vec()));
    });
    let file = record(&mut ctx, |c| {
        c.call(0x458476, Regs { eax: BUF, edx: 2, ..Regs::default() }, &[]);
    });
    assert_eq!(file, b"ab");
}
