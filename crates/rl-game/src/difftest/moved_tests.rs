//! Fixtures and moved state ([`super::moved`]): the random seed, and the projectiles' table for state in a
//! heap block, on made-up fixtures. The last test runs the recorded ones, where there are any.

use super::*;
use crate::layout::economy::{StockEntry, StockRecord, Storage, StorageRecord};
use crate::layout::projectiles::{PROJECTILES_PTR, Projectile, ProjectileRecord};
use crate::port::port;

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

// ---------------------------------------------------------------- the recorded fixtures

thread_local! {
    static CALL: RefCell<Fixture> = RefCell::default();
}

/// Does what the original did, by the fixture: moved state in the struct, the rest in memory.
fn as_recorded(ctx: &mut Ctx, regs: &mut Regs) {
    let f = CALL.take();
    // The record's address is in EAX wherever the pointer to the table is not read.
    ctx.reference(regs.eax, &[FIELD]);
    let table = ctx.address(Ref::In(FIELD, 0));
    for (a, bytes) in &f.writes {
        for (a, &b) in (*a..).zip(bytes) {
            if (table..table + LEN).contains(&a) {
                let at = (a - table) as usize;
                let record = &mut ctx.state_mut().projectiles.records[at / 0x38];
                let mut bytes = record.to_bytes();
                bytes[at % 0x38] = b;
                *record = ProjectileRecord::from_bytes(&bytes);
            } else if (SEED..SEED + 4).contains(&a) {
                let seed = &mut ctx.state_mut().rng.seed;
                let shift = (a - SEED) * 8;
                *seed = *seed & !(0xff << shift) | (b as u32) << shift;
            } else if (STOCK..STOCK + STOCK_LEN).contains(&a) {
                let (i, at) =
                    (((a - STOCK) / StockEntry::STRIDE) as usize, ((a - STOCK) % StockEntry::STRIDE) as usize);
                let record = &mut ctx.state_mut().economy.stock[i];
                let mut bytes = record.to_bytes();
                bytes[at] = b;
                *record = StockRecord::from_bytes(&bytes);
            } else if (STORAGE..STORAGE + STORAGE_LEN).contains(&a) {
                let (i, at) = (((a - STORAGE) / Storage::STRIDE) as usize, ((a - STORAGE) % Storage::STRIDE) as usize);
                let record = &mut ctx.state_mut().economy.storage[i];
                let mut bytes = record.to_bytes();
                bytes[at] = b;
                *record = StorageRecord::from_bytes(&bytes);
            } else {
                ctx.wr8(a, b);
            }
        }
    }
    *regs = Regs { esp: f.entry.esp, ..f.exit };
    if let Some([_, x]) = &f.fpu {
        ctx.set_fpu(x);
    }
}

/// Where the table is in every recorded call.
const RECORDED: u32 = 0x1245_6810;
const STOCK: u32 = StockEntry::BASE;
const STOCK_LEN: u32 = StockEntry::COUNT * StockEntry::STRIDE;
const STORAGE: u32 = Storage::BASE;
const STORAGE_LEN: u32 = Storage::COUNT * Storage::STRIDE;

/// The calls of `dir` that touch the projectiles, the stock and the storage figures: how many of each. What the original did, put through the struct,
/// has to come out as recorded.
fn recorded_calls(dir: &std::path::Path) -> [usize; 3] {
    let mut n = [0; 3];
    for file in std::fs::read_dir(dir).unwrap() {
        let file = file.unwrap().path();
        let f = Fixture::from_bytes(&std::fs::read(&file).unwrap()).unwrap();
        let touched = [(RECORDED, LEN), (STOCK, STOCK_LEN), (STORAGE, STORAGE_LEN)]
            .map(|(at, len)| f.reads.iter().chain(&f.writes).any(|(a, v)| *a < at + len && a + v.len() as u32 > at));
        if touched == [false; 3] {
            continue;
        }
        let port = port::find(f.addr).expect("ported");
        let recorded = Port { name: "as recorded", clobbers: &[], resumable: false, call: as_recorded, ..*port };
        for fill in FILLS {
            CALL.set(f.clone());
            let (r, _) = run_once(&State::default(), &recorded, &f, &Options::default(), fill);
            assert!(r.passed(), "{}: {r}", file.display());
        }
        (0..3).for_each(|i| n[i] += touched[i] as usize);
    }
    n
}

/// `RL_FIXTURES=dir cargo test --release -p rl-game recorded_calls -- --ignored --nocapture`.
#[test]
#[ignore = "needs the local fixtures (RL_FIXTURES)"]
fn recorded_calls_with_moved_state_in_structs() {
    let dirs = std::fs::read_dir(std::env::var_os("RL_FIXTURES").expect("RL_FIXTURES")).unwrap();
    let dirs = std::sync::Mutex::new(dirs);
    let work = || {
        let mut n = [0; 3];
        loop {
            let Some(d) = dirs.lock().unwrap().next() else { return n };
            let m = recorded_calls(&d.unwrap().path());
            (0..3).for_each(|i| n[i] += m[i]);
        }
    };
    let n = std::thread::scope(|s| {
        let all = [0; 8].map(|_| s.spawn(work)).map(|t| t.join().expect("no failure"));
        [0, 1, 2].map(|i| all.iter().map(|n| n[i]).sum::<usize>())
    });
    println!("calls through the structs: {} projectiles, {} stock, {} storage", n[0], n[1], n[2]);
    assert!(n.iter().all(|n| *n > 0));
}
