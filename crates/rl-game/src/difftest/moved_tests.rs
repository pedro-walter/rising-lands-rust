//! Fixtures and moved state ([`super::moved`]): the random seed, and the projectiles' table for state in a
//! heap block, on made-up fixtures. The last test runs the recorded ones, where there are any.

use super::*;
use crate::layout::buildings::{Building, ClanList};
use crate::layout::players::LocalClan;
use crate::layout::projectiles::{PROJECTILES_PTR, Projectile};
use crate::layout::units::{UNITS_PTR, Unit};
use crate::port::port;
use std::collections::BTreeMap;

const FIELD: &str = "projectiles.records";

const SEED: u32 = 0x497164;
const PTR: u32 = PROJECTILES_PTR.addr;
const TABLE: u32 = 0x1200_0010;
const LEN: u32 = 100 * Projectile::STRIDE;
const ESP: u32 = 0x0f0f_f000;
const RET: u32 = 0x0040_2000;

/// A call with these bytes read and written; the port leaves the registers alone.
fn fixture(addr: u32, eax: u32, reads: &[(u32, &[u8])], writes: &[(u32, &[u8])]) -> Fixture {
    let own = |v: &[(u32, &[u8])]| v.iter().map(|(a, b)| (*a, b.to_vec())).collect::<Vec<_>>();
    let entry = Regs { eax, esp: ESP, eflags: 0x202, ..Regs::default() };
    let exit = Regs { esp: ESP + 4, ..entry };
    let mut reads = own(reads);
    reads.push((ESP, RET.to_le_bytes().to_vec()));
    Fixture { addr, entry, exit, exit_eip: RET, reads, writes: own(writes), ..Fixture::default() }
}

fn check(empty: &State, f: &Fixture) -> Report {
    run_from(empty, port::find(f.addr).expect("a test port"), f, &Options::default())
}

/// The record that the original has at the address `p`.
fn index(ctx: &mut Ctx, p: u32) -> usize {
    match ctx.reference(p, &[FIELD]) {
        Ref::In(_, at) => (at / Projectile::STRIDE) as usize,
        Ref::Raw(p) => panic!("{p:#x} is not in the table"),
    }
}

// ---------------------------------------------------------------- the seed

/// Draws, but from the seed's old place.
#[port(0x7100, abi = "")]
fn draws_at_the_old_place(ctx: &mut Ctx) {
    let mut s = ctx.rd32(SEED);
    crate::rng::step(&mut s);
    ctx.wr32(SEED, s);
}

#[test]
fn the_old_place_of_moved_state_is_an_error() {
    // Read, written and read by an import: the result is right, the place is not.
    let r = check(&State::default(), &fixture(0x7100, 0, &[(SEED, &[1, 0, 0, 0])], &[(SEED, &[0xa7, 0x41, 0, 0])]));
    assert!(r.writes.is_empty() && r.stray_reads.is_empty(), "{r}");
    let e = "the old place of `rng.seed`, which a struct owns now";
    assert_eq!(r.moved, [format!("a read of {e}"), format!("a write to {e}")]);
    assert!(!r.passed() && r.to_string().contains("moved state: a read of the old place of `rng.seed`"), "{r}");
}

/// Adds the seed's lowest byte to the byte at 0x5000, unless that is 9.
#[port(0x7104, abi = "")]
fn adds_the_seed(ctx: &mut Ctx) {
    let (seed, v) = (ctx.state().rng.seed as u8, ctx.rd8(0x5000));
    ctx.wr8(0x5000, if v == 9 { v } else { v.wrapping_add(seed) });
}

#[test]
fn a_byte_the_original_did_not_read_is_found_by_its_effect() {
    // The original's result is what the first filling gives, by chance: the second does not.
    let r =
        check(&State::default(), &fixture(0x7104, 0, &[(0x5000, &[1])], &[(0x5000, &[1u8.wrapping_add(FILLS[0])])]));
    assert!(r.moved[0].contains("the original did not read"), "{r}");
    assert_eq!(r.writes.len(), 1);
    // Looked at and without effect: allowed.
    assert!(check(&State::default(), &fixture(0x7104, 0, &[(0x5000, &[9])], &[(0x5000, &[9])])).passed());
    // Read by the original as well.
    let f = fixture(0x7104, 0, &[(0x5000, &[1]), (SEED, &[2, 0, 0, 0])], &[(0x5000, &[3])]);
    assert!(check(&State::default(), &f).passed());
}

#[test]
fn a_write_of_the_filling_is_not_lost() {
    // `bump_seed` writes without reading: x + 1 with every byte as one filling or the other.
    for fill in FILLS {
        let v = u32::from_le_bytes([fill; 4]);
        let f = |v: u32| fixture(0x470520, v - 1, &[], &[(SEED, &v.to_le_bytes())]);
        assert!(check(&State::default(), &f(v)).passed());
        // The original wrote nothing there, or something else.
        assert!(!check(&State::default(), &Fixture { writes: vec![], ..f(v) }).passed());
        assert!(!check(&State::default(), &Fixture { writes: vec![(SEED, vec![1, 2, 3, 4])], ..f(v) }).passed());
        // The original wrote it, the port does nothing.
        assert!(!check(&State::default(), &Fixture { addr: 0x7108, ..f(v) }).passed());
    }
}

/// Looks at the seed and does nothing.
#[port(0x7108, abi = "")]
fn only_looks(ctx: &mut Ctx) {
    std::hint::black_box(ctx.state().rng.seed);
}

// ---------------------------------------------------------------- a heap block

/// The original's record of the address `p` + 0x38, as an address again.
#[port(0x7124, abi = "eax=p:u32 -> eax")]
fn next_record(ctx: &mut Ctx, p: u32) -> u32 {
    let i = index(ctx, p) as u32 + 1;
    ctx.address(Ref::In(FIELD, i * Projectile::STRIDE))
}

/// Writes the table inside `with_memory`, after a change of the struct and before another.
#[port(0x7128, abi = "")]
fn changes_on_both_sides(ctx: &mut Ctx) {
    Projectile::at(1).set_active(ctx, 5);
    let table = PROJECTILES_PTR.get(ctx);
    ctx.with_memory(|c| {
        let v = c.rd8(table + 0x38 + 2);
        c.wr8(table + 0x38 + 3, v + 1);
    });
    let r = Projectile::at(1);
    r.set_byte_4(ctx, r.byte_3(ctx) + 1);
}

#[test]
fn records_are_found_through_the_blocks_pointer() {
    let ptr = TABLE.to_le_bytes();
    let rec = TABLE + 7 * Projectile::STRIDE;
    let mut f = fixture(0x46fe9a, 7, &[(PTR, &ptr), (rec + 0xc, &[0x20, 0, 0x40, 0])], &[]);
    f.exit.eax = 0x201;
    let r = check(&State::default(), &f);
    assert!(r.passed(), "{r}");
    // Another record: bytes that the original did not read.
    f.entry.eax = 8;
    assert!(!check(&State::default(), &f).passed());
}

#[test]
fn a_whole_table_of_unknown_bytes_is_written() {
    let one: &[u8] = &[0];
    let writes: Vec<_> = (0..100).map(|i| (TABLE + i * Projectile::STRIDE + 2, one)).collect();
    let mut f = fixture(0x46e00a, 0, &[(PTR, &TABLE.to_le_bytes())], &writes);
    assert!(check(&State::default(), &f).passed());
    f.writes.pop();
    let r = check(&State::default(), &f);
    assert_eq!(r.writes, [(TABLE + LEN - 0x38 + 2, vec![], vec![Some(0)])], "an extra write: {r}");
}

/// One straight step along x, the record given by its address alone.
fn walk_fixture(at: u32) -> Fixture {
    let reads: [(u32, &[u8]); 5] = [
        (at + 8, &[0x10, 0x20, 0, 0]),
        (at + 0x2c, &[1, 0]),
        (at + 0x2e, &[0xff, 0xff]),
        (at + 0x32, &[3, 0]),
        (at + 0x34, &[2, 0]),
    ];
    let writes: [(u32, &[u8]); 3] =
        [(at + 8, &[0x11, 0x20, 0, 0, 0x11, 0, 1, 0]), (at + 0x2e, &[2, 0]), (at + 0x34, &[1, 0])];
    fixture(0x46e4ca, at, &reads, &writes)
}

#[test]
fn a_records_address_in_a_register_places_the_block() {
    let at = TABLE + 3 * Projectile::STRIDE;
    let f = walk_fixture(at);
    let r = check(&State::default(), &f);
    assert!(r.passed(), "{r}");
    // With the pointer known, the address is in the block it points to.
    let mut known = f.clone();
    known.reads.push((PTR, TABLE.to_le_bytes().to_vec()));
    assert!(check(&State::default(), &known).passed());
    // A wrong step is seen.
    let mut bad = f;
    bad.writes[0].1[0] = 0x12;
    let r = check(&State::default(), &bad);
    assert_eq!(r.writes, [(at + 8, vec![0x12], vec![Some(0x11)])], "{r}");
    // And addresses go back to registers.
    let mut f = fixture(0x7124, at, &[], &[]);
    f.exit.eax = at + Projectile::STRIDE;
    assert!(check(&State::default(), &f).passed());
}

#[test]
fn a_block_that_is_allocated_or_changed_in_memory_carries_over() {
    let ptr = TABLE.to_le_bytes();
    let rec = TABLE + 0x38;
    let f = fixture(0x7128, 0, &[(PTR, &ptr)], &[(rec + 2, &[5, 6, 7])]);
    let r = check(&State::default(), &f);
    assert!(r.passed(), "{r}");
}

/// `projectiles::clear_active` as it was before the table moved.
#[port(0x7110, abi = "", clobbers = "eax, eflags")]
fn clears_at_the_old_place(ctx: &mut Ctx) {
    let table = PROJECTILES_PTR.get(ctx);
    (0..100).for_each(|i| ctx.wr8(table + i * Projectile::STRIDE + 2, 0));
}

#[test]
fn a_port_that_still_uses_the_table_in_memory_fails() {
    let one: &[u8] = &[0];
    let writes: Vec<_> = (0..100).map(|i| (TABLE + i * Projectile::STRIDE + 2, one)).collect();
    let r = check(&State::default(), &fixture(0x7110, 0, &[(PTR, &TABLE.to_le_bytes())], &writes));
    assert!(r.writes.is_empty() && r.moved.len() == 1 && r.moved[0].contains("`projectiles.records`"), "{r}");
}

/// Moves the table to memory and back after a look at a record.
#[port(0x7114, abi = "")]
fn looks_and_goes_to_memory(ctx: &mut Ctx) {
    std::hint::black_box(Projectile::at(1).kind(ctx));
    ctx.with_memory(|_| ());
}

#[test]
fn only_a_part_that_is_used_makes_a_call_run_twice() {
    let ptr = TABLE.to_le_bytes();
    let seed: (u32, &[u8]) = (SEED, &[1, 0, 0, 0]);
    let twice = |addr, reads: &[(u32, &[u8])]| {
        let f = fixture(addr, 0, reads, &[]);
        let port = port::find(addr).expect("a test port");
        run_once(&State::default(), port, &f, &Options::default(), FILLS[0]).1
    };
    // The table's bytes are not known, the seed is: a call that looks at the seed alone.
    assert!(!twice(0x7108, &[(PTR, &ptr), seed]));
    assert!(twice(0x7108, &[(PTR, &ptr)]));
    // A look at the table, also when the state has been in memory since.
    assert!(twice(0x46e00a, &[(PTR, &ptr), seed]));
    assert!(twice(0x7114, &[(PTR, &ptr), seed]));
}

/// Adds one to the byte of the hostile acts that lies past the local clan.
#[port(0x712c, abi = "")]
fn adds_past_the_end(ctx: &mut Ctx) {
    let past = LocalClan::at(1);
    let v = past.clan(ctx);
    past.set_clan(ctx, v.wrapping_add(1));
}

#[test]
fn a_place_past_the_end_that_another_struct_owns() {
    let r = check(&State::default(), &fixture(0x712c, 0, &[(0x508045, &[7])], &[(0x508045, &[8])]));
    assert!(r.passed(), "{r}");
    // Not read by the original: the first filling gives this result, the second does not.
    let v = FILLS[0].wrapping_add(1);
    let r = check(&State::default(), &fixture(0x712c, 0, &[], &[(0x508045, &[v])]));
    assert!(r.moved.iter().any(|m| m.contains("the original did not read")), "{r}");
}

/// Changes a record on each of the table's two pages.
#[port(0x7130, abi = "")]
fn changes_two_records(ctx: &mut Ctx) {
    for i in [1, 90] {
        let r = Projectile::at(i);
        let v = r.byte_3(ctx);
        r.set_byte_4(ctx, v.wrapping_add(1));
    }
}

/// The table goes through its struct by pages ([`super::moved`]): the fixture knows a byte of the first page
/// and none of the second. A wrong, an extra and a missing write are found on both.
#[test]
fn a_wrong_byte_is_found_on_a_known_and_on_an_unknown_page() {
    const { assert!(TABLE >> 12 != (TABLE + 90 * Projectile::STRIDE) >> 12) };
    let ptr = TABLE.to_le_bytes();
    let near = TABLE + Projectile::STRIDE;
    let far = TABLE + 90 * Projectile::STRIDE;
    let run = |reads: &[(u32, &[u8])], writes: &[(u32, &[u8])]| {
        check(&State::default(), &fixture(0x7130, 0, &[&[(PTR, &ptr[..])], reads].concat(), writes))
    };
    let r = run(&[(near + 3, &[7]), (far + 3, &[8])], &[(near + 4, &[8]), (far + 4, &[9])]);
    assert!(r.passed(), "{r}");
    // The second page only written by the original, only read, or not known at all.
    let fill = FILLS[0].wrapping_add(1);
    let r = run(&[(near + 3, &[7])], &[(near + 4, &[8]), (far + 4, &[fill])]);
    assert!(r.moved.iter().any(|m| m.contains("the original did not read")), "{r}");
    let r = run(&[(near + 3, &[7]), (far + 3, &[8])], &[(near + 4, &[8])]);
    assert_eq!(r.writes, [(far + 4, vec![], vec![Some(9)])], "{r}");
    let r = run(&[(near + 3, &[7])], &[(near + 4, &[8])]);
    assert_eq!(r.writes, [(far + 4, vec![], vec![Some(fill)])], "{r}");
    let r = run(&[(near + 3, &[7]), (far + 3, &[8])], &[(near + 4, &[9]), (far + 4, &[9])]);
    assert_eq!(r.writes, [(near + 4, vec![9], vec![Some(8)])], "{r}");
    // Written by the original and not by the port, on a page that it reads nothing of.
    let r = run(&[(near + 3, &[7]), (far + 3, &[8])], &[(near + 4, &[8]), (far + 4, &[9]), (TABLE + LEN - 1, &[1])]);
    assert_eq!(r.writes, [(TABLE + LEN - 1, vec![1], vec![Some(FILLS[0])])], "{r}");
}

// ---------------------------------------------------------------- the buildings

/// Raises the damage of building AL and the count of the list that lies where building 1000 would, past the table.
#[port(0x7134, abi = "eax=id:u32")]
fn changes_a_building_and_a_list(ctx: &mut Ctx, id: u32) {
    let b = Building::at(id);
    let v = b.alternate_progress(ctx);
    b.set_alternate_progress(ctx, v.wrapping_add(1));
    let past = Building::at(1000);
    let v = past.field_80(ctx);
    past.set_field_80(ctx, v.wrapping_add(1));
}

/// The number of a building past the table gives a list of the clans, whose struct has the value.
#[test]
fn a_building_past_the_table_is_a_list_of_the_clans() {
    let (at, list) = (Building::at(7).address() + 6, Building::at(1000).address() + 0x80);
    let run =
        |reads: &[(u32, &[u8])], writes: &[(u32, &[u8])]| check(&State::default(), &fixture(0x7134, 7, reads, writes));
    let r = run(&[(at, &[1, 0]), (list, &[4, 0])], &[(at, &[2]), (list, &[5])]);
    assert!(r.passed(), "{r}");
    let r = run(&[(at, &[1, 0]), (list, &[4, 0])], &[(at, &[2]), (list, &[6])]);
    assert_eq!(r.writes, [(list, vec![6], vec![Some(5)])], "{r}");
    let r = run(&[(at, &[1, 0])], &[(at, &[2]), (list, &[FILLS[0].wrapping_add(1), FILLS[0]])]);
    assert!(r.moved.iter().any(|m| m.contains("the original did not read")), "{r}");
}

/// Reads and writes a building where the original has it.
#[port(0x7138, abi = "")]
fn changes_a_building_at_the_old_place(ctx: &mut Ctx) {
    let at = Building::at(7).address() + 6;
    let v = ctx.rd16(at);
    ctx.wr16(at, v + 1);
}

#[test]
fn a_port_that_still_uses_a_building_in_memory_fails() {
    let at = Building::at(7).address() + 6;
    let r = check(&State::default(), &fixture(0x7138, 0, &[(at, &[1, 0])], &[(at, &[2])]));
    assert!(r.writes.is_empty() && r.moved.len() == 2 && r.moved[0].contains("`buildings.records`"), "{r}");
}

// ---------------------------------------------------------------- the units

const UNITS: u32 = 0x1080_0000;

/// Raises the rations of unit AX and gives back the address of its load.
#[port(0x713c, abi = "eax=slot:u16 -> eax")]
fn feeds_a_unit(ctx: &mut Ctx, slot: u16) -> crate::groups::List {
    let u = Unit::at(slot as u32);
    let v = u.rations(ctx);
    u.set_rations(ctx, v.wrapping_add(1));
    u.load()
}

/// The address of a unit's list, given or returned, is made with the pointer that the fixture has.
#[test]
fn a_unit_s_address_goes_out_by_the_pointer() {
    let at = UNITS + 7 * 0x114;
    let run = |to: u32| {
        let mut f = fixture(0x713c, 7, &[(UNITS_PTR.addr, &UNITS.to_le_bytes()), (at + 4, &[1, 0])], &[(at + 4, &[2])]);
        f.exit.eax = to;
        check(&State::default(), &f)
    };
    let r = run(at + 0xa);
    assert!(r.passed(), "{r}");
    assert_eq!(run(at).regs, [("eax", at, at + 0xa)]);
}

/// Reads and writes a unit where the original has it.
#[port(0x7140, abi = "")]
fn changes_a_unit_at_the_old_place(ctx: &mut Ctx) {
    let at = Unit::at(7).address(ctx) + 4;
    let v = ctx.rd16(at);
    ctx.wr16(at, v + 1);
}

#[test]
fn a_port_that_still_uses_a_unit_in_memory_fails() {
    let at = UNITS + 7 * 0x114 + 4;
    let reads: &[(u32, &[u8])] = &[(UNITS_PTR.addr, &UNITS.to_le_bytes()), (at, &[1, 0])];
    let r = check(&State::default(), &fixture(0x7140, 0, reads, &[(at, &[2])]));
    assert!(r.writes.is_empty() && r.moved.len() == 2 && r.moved[0].contains("`units.records`"), "{r}");
}

/// A list in the heap that is no unit's: the port does not read the pointer of the unit table, as the original does not.
#[test]
fn a_list_elsewhere_in_the_heap_needs_no_unit_table() {
    let mut f = fixture(0x447107, UNITS + 0x20, &[(UNITS + 0x20, &[3, 0])], &[]);
    f.exit.eax = UNITS + 3;
    let r = check(&State::default(), &f);
    assert!(r.passed(), "{r}");
}

// ---------------------------------------------------------------- the recorded fixtures

thread_local! {
    static CALL: RefCell<Fixture> = RefCell::default();
}

/// The moved fields, and their size where there is a block. Not the seed: every call that draws has it.
const FIELDS: [(&str, u32); 13] = [
    (FIELD, LEN),
    ("economy.stock", 0x80),
    ("economy.storage", 24),
    ("players.records", 0x64),
    ("players.saved records", 0x64),
    ("players.hostile acts", 0x64),
    ("players.pair flags", 0x40),
    ("players.thefts left", 4),
    ("players.grudge events", 22 * 16),
    ("players.new game, local clan", 4),
    ("buildings.records", Building::COUNT * Building::STRIDE),
    ("buildings.lists by clan", ClanList::COUNT * ClanList::STRIDE),
    ("units.records", Unit::COUNT * Unit::STRIDE),
];

/// Does what the original did, by the fixture: moved state in the struct, the rest in memory.
fn as_recorded(ctx: &mut Ctx, regs: &mut Regs) {
    let f = CALL.take();
    // The record's address is in EAX wherever the pointer to the table is not read.
    ctx.reference(regs.eax, &[FIELD]);
    let places = FIELDS.map(|(name, len)| (name, ctx.address(Ref::In(name, 0)), len));
    let mut own: BTreeMap<&str, Vec<(u32, u8)>> = BTreeMap::new();
    for (a, bytes) in &f.writes {
        for (a, &b) in (*a..).zip(bytes) {
            if let Some((name, at, _)) = places.iter().find(|(_, at, len)| (*at..at + len).contains(&a)) {
                own.entry(name).or_default().push((a - at, b));
            } else if (SEED..SEED + 4).contains(&a) {
                own.entry("rng.seed").or_default().push((a - SEED, b));
            } else {
                ctx.wr8(a, b);
            }
        }
    }
    own.into_iter().for_each(|(name, set)| ctx.state_mut().poke(name, set));
    *regs = Regs { esp: f.entry.esp, ..f.exit };
    if let Some([_, x]) = &f.fpu {
        ctx.set_fpu(x);
    }
}

/// Where the projectiles' table is in every recorded call.
const RECORDED: u32 = 0x1245_6810;

/// Where a field is in the call `f`, if it reads the pointer to it.
fn place(f: &Fixture, name: &str) -> Option<u32> {
    let known = |ptr: u32| {
        let (at, v) = f.reads.iter().find(|(a, v)| *a <= ptr && ptr + 4 <= a + v.len() as u32)?;
        let i = (ptr - at) as usize;
        Some(u32::from_le_bytes(v[i..i + 4].try_into().expect("a dword")))
    };
    match crate::digest::Field::named(name).expect("a field").place {
        crate::digest::Place::At(at) => Some(at),
        _ if name == FIELD => Some(RECORDED),
        crate::digest::Place::Block(ptr) => known(ptr),
        _ => panic!("`{name}`"),
    }
}

/// The calls of `dir` that touch moved fields: how many of each. What the original did, put through the struct,
/// has to come out as recorded.
fn recorded_calls(dir: &std::path::Path) -> [usize; FIELDS.len()] {
    let mut n = [0; FIELDS.len()];
    for file in std::fs::read_dir(dir).unwrap() {
        let file = file.unwrap().path();
        let f = Fixture::from_bytes(&std::fs::read(&file).unwrap()).unwrap();
        let touched = FIELDS.map(|(name, len)| {
            let hit = |at: u32| f.reads.iter().chain(&f.writes).any(|(a, v)| *a < at + len && a + v.len() as u32 > at);
            place(&f, name).is_some_and(hit)
        });
        if touched.iter().all(|t| !t) {
            continue;
        }
        let port = port::find(f.addr).expect("ported");
        let recorded = Port { name: "as recorded", clobbers: &[], resumable: false, call: as_recorded, ..*port };
        for fill in FILLS {
            CALL.set(f.clone());
            let (r, _) = run_once(&State::default(), &recorded, &f, &Options::default(), fill);
            assert!(r.passed(), "{}: {r}", file.display());
        }
        n.iter_mut().zip(touched).for_each(|(n, t)| *n += t as usize);
    }
    n
}

/// `RL_FIXTURES=dir cargo test --release -p rl-game recorded_calls -- --ignored --nocapture`.
#[test]
#[ignore = "needs the local fixtures (RL_FIXTURES)"]
fn recorded_calls_with_moved_state_in_structs() {
    let dirs = std::fs::read_dir(std::env::var_os("RL_FIXTURES").expect("RL_FIXTURES")).unwrap();
    let dirs = std::sync::Mutex::new(dirs);
    let add = |n: &mut [usize; FIELDS.len()], m: [usize; FIELDS.len()]| n.iter_mut().zip(m).for_each(|(n, m)| *n += m);
    let work = || {
        let mut n = [0; FIELDS.len()];
        loop {
            let Some(d) = dirs.lock().unwrap().next() else { return n };
            add(&mut n, recorded_calls(&d.unwrap().path()));
        }
    };
    let mut n = [0; FIELDS.len()];
    std::thread::scope(|s| {
        [0; 8].map(|_| s.spawn(work)).into_iter().for_each(|t| add(&mut n, t.join().expect("no failure")));
    });
    FIELDS.iter().zip(n).for_each(|((name, _), n)| println!("{n:6} calls through the structs: {name}"));
    assert!(n.iter().all(|n| *n > 0));
}
