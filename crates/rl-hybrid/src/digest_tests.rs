use super::*;
use crate::core::{HEAP_BASE, wr_bytes, wr32};
use crate::lockstep::{Config, Lockstep, state_dump};
use crate::testing::com_core;
use rl_game::digest::digests;

/// The projectile table's pointer, and the RNG seed.
const PROJECTILES: u32 = 0x5080f0;
const SEED: u32 = 0x497164;

/// A core in lockstep whose hashed state is the writable sections and one block, the projectiles'.
fn core(block: u32) -> Core {
    let mut c = com_core();
    let image = vec![(0x494000, 0x499800), (0x49a000, 0x522400)];
    c.lockstep = Some(Box::new(Lockstep::new(&Config { heap: true, fps: 30.0, ..Default::default() }, image).unwrap()));
    c.heap.sizes.insert(block, 0x15e0);
    wr32(&mut c, PROJECTILES, block);
    wr_bytes(&mut c, block + 0x38 * 2, &[7, 1, 2, 3]);
    c
}

fn dump(c: &Core) -> Dump {
    Dump::parse(&state_dump(c)).unwrap()
}

#[test]
fn a_dump_reads_as_the_memory_it_was_taken_from() {
    let c = core(HEAP_BASE + 0x100);
    let d = dump(&c);
    assert_eq!((d.ranges().len(), d.heap()), (3, &[(HEAP_BASE + 0x100, HEAP_BASE + 0x16e0)][..]));
    assert_eq!(d.rd32(PROJECTILES), HEAP_BASE + 0x100);
    assert_eq!(d.rd32(HEAP_BASE + 0x170), 0x0302_0107);
    // Across the start and the end of a range, and outside every range.
    assert_eq!((d.rd32(HEAP_BASE + 0xfe), d.rd32(HEAP_BASE + 0x16de), d.rd32(0x40_0000)), (0, 0, 0));
    let ranges = hashed_ranges(&c);
    assert_eq!(digests(&d.memory()), digests(&Memory::new(&c, heap(&ranges))));
    assert!(Dump::parse(b"nothing").is_err());
}

#[test]
fn a_difference_names_its_owner_field_and_record() {
    let mut c = core(HEAP_BASE + 0x100);
    let a = dump(&c);
    let same = compare(&a, &a);
    assert!(same.fields.is_empty() && same.rest.is_empty() && !same.moved);
    wr_bytes(&mut c, HEAP_BASE + 0x100 + 0x38 * 2 + 0x18, &[5]);
    wr32(&mut c, SEED, 0x0100_0000);
    // Two holes of the table: 0x4e2070.. and 0x5223d8..
    wr_bytes(&mut c, 0x4e2071, &[1, 0, 0, 1]);
    wr_bytes(&mut c, 0x4e20ff, &[1]);
    let d = compare(&a, &dump(&c));
    assert_eq!(d.owners(), [Owner::Rng, Owner::Projectiles]);
    let p = &d.fields[1];
    assert_eq!((p.field, p.count, p.place.as_str()), ("projectiles.records", 1, "record 2 frame +0x18"));
    assert_eq!((p.bytes[0][0], p.bytes[1][0]), (0, 5));
    assert_eq!((d.fields[0].at, d.fields[0].place.as_str()), (3, "+0x3"));
    assert_eq!(d.rest, [(0x4e2071, 0x4e2075), (0x4e20ff, 0x4e2100)]);
}

#[test]
fn a_moved_block_is_no_difference_and_a_missing_one_is() {
    let a = dump(&core(HEAP_BASE + 0x100));
    let d = compare(&a, &dump(&core(HEAP_BASE + 0x4000)));
    assert!(d.fields.is_empty() && d.rest.is_empty() && d.moved, "{d:?}");
    // Freed: the field is empty in the second.
    let mut c = core(HEAP_BASE + 0x100);
    c.heap.sizes.clear();
    let d = compare(&a, &dump(&c));
    assert_eq!(d.fields.len(), 1);
    assert_eq!((d.fields[0].count, d.fields[0].bytes[1].len()), (0x15e0, 0));
    // A block nobody points to, in the second only.
    let mut c = core(HEAP_BASE + 0x100);
    c.heap.sizes.insert(HEAP_BASE + 0x4000, 0x20);
    assert_eq!(compare(&a, &dump(&c)).rest, [(HEAP_BASE + 0x4000, HEAP_BASE + 0x4020)]);
}

#[test]
fn each_frame_writes_a_line() {
    let p = std::env::temp_dir().join(format!("rl-digest-{}", std::process::id()));
    let mut c = core(HEAP_BASE + 0x100);
    end_frame(&mut c);
    c.digest = Some(Box::new(Trace::create(&p).unwrap()));
    crate::lockstep::end_frame(&mut c);
    wr32(&mut c, SEED, 9);
    crate::lockstep::end_frame(&mut c);
    drop(c);
    let t = std::fs::read_to_string(&p).unwrap();
    std::fs::remove_file(&p).unwrap();
    let lines: Vec<&str> = t.lines().collect();
    assert_eq!((lines.len(), lines[0]), (3, header().as_str()));
    let differ: Vec<usize> =
        lines[1].split(' ').zip(lines[2].split(' ')).enumerate().filter(|(_, (a, b))| a != b).map(|(i, _)| i).collect();
    assert_eq!(differ, [Owner::Rng as usize]);
    assert!(Trace::create(std::path::Path::new("/nonexistent/x")).is_err());
}
