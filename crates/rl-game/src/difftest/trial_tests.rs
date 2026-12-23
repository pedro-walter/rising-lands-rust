//! Fixtures and moved state ([`super::moved`]): the random seed, and the projectiles' table as a trial of
//! state in a heap block ([`crate::bridge::trial`]), on made-up fixtures. The last tests run the
//! recorded ones, where there are any.

use super::*;
use crate::bridge::trial::{FIELD, Trial};
use crate::layout::projectiles::{PROJECTILES_PTR, Projectile};
use crate::port::port;

const SEED: u32 = 0x497164;
const PTR: u32 = PROJECTILES_PTR.addr;
const TABLE: u32 = 0x1200_0010;
const LEN: u32 = 100 * Projectile::STRIDE;
const ESP: u32 = 0x0f0f_f000;
const RET: u32 = 0x0040_2000;

fn moved() -> State {
    State { trial: Trial { on: true, ..Trial::default() }, ..State::default() }
}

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
    let r = check(&State::default(), &fixture(0x7104, 0, &[(0x5000, &[1])], &[(0x5000, &[1u8.wrapping_add(FILLS[0])])]));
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

/// `projectiles::tile_of` for the owned table.
#[port(0x7110, abi = "eax=index:u16 -> eax", clobbers = "eflags")]
fn tile_of(ctx: &mut Ctx, index: u16) -> u32 {
    let t = &ctx.state().trial;
    (t.word(index as usize, 0xc) as u32 >> 5) + ((t.word(index as usize, 0xe) as u32 >> 5) << 8)
}

/// `projectiles::clear_active`.
#[port(0x7114, abi = "", clobbers = "eax, eflags")]
fn clear_active(ctx: &mut Ctx) {
    ctx.state_mut().trial.records.iter_mut().for_each(|r| r[2] = 0);
}

/// `projectiles::step_walk`, which gets the record's address.
#[port(0x7118, abi = "eax=p:u32", clobbers = "eflags")]
fn step_walk(ctx: &mut Ctx, p: u32) {
    let i = index(ctx, p);
    let t = &mut ctx.state_mut().trial;
    if t.word(i, 0x34) == 0 {
        return;
    }
    let straight = (t.word(i, 0x2e) as i16) < 0;
    let (step, add) = if straight { (0x2c, 0x32) } else { (0x2a, 0x30) };
    let pos = u32::from_le_bytes(t.records[i][8..12].try_into().unwrap());
    let pos = pos.wrapping_add(t.word(i, step) as i16 as u32);
    let (error, steps) = (t.word(i, 0x2e).wrapping_add(t.word(i, add)), t.word(i, 0x34) - 1);
    t.set(i, 8, &pos.to_le_bytes());
    t.set(i, 0xc, &(pos as u16 & 0x1fff).to_le_bytes());
    t.set(i, 0xe, &((pos >> 13) as u16).to_le_bytes());
    t.set(i, 0x2e, &error.to_le_bytes());
    t.set(i, 0x34, &steps.to_le_bytes());
}

/// `projectiles::alloc_table`: the block comes into being while the memory has the truth.
#[port(0x711c, abi = "", clobbers = "eax, eflags")]
fn alloc_table(ctx: &mut Ctx) {
    ctx.with_memory(crate::projectiles::alloc_table);
}

/// `projectiles::save::load`: the file is read into the original's memory.
#[port(0x7120, frame = 0x8, abi = "", clobbers = "eax, eflags")]
fn load(ctx: &mut Ctx) {
    ctx.with_memory(crate::projectiles::save::load);
}

/// The original's record of the address `p` + 0x38, as an address again.
#[port(0x7124, abi = "eax=p:u32 -> eax")]
fn next_record(ctx: &mut Ctx, p: u32) -> u32 {
    let i = index(ctx, p) as u32 + 1;
    ctx.address(Ref::In(FIELD, i * Projectile::STRIDE))
}

/// Writes the table inside `with_memory`, after a change of the struct and before another.
#[port(0x7128, abi = "")]
fn changes_on_both_sides(ctx: &mut Ctx) {
    ctx.state_mut().trial.records[1][2] = 5;
    let table = PROJECTILES_PTR.get(ctx);
    ctx.with_memory(|c| {
        let v = c.rd8(table + 0x38 + 2);
        c.wr8(table + 0x38 + 3, v + 1);
    });
    let t = &mut ctx.state_mut().trial;
    t.records[1][4] = t.records[1][3] + 1;
}

#[test]
fn records_are_found_through_the_blocks_pointer() {
    let ptr = TABLE.to_le_bytes();
    let rec = TABLE + 7 * Projectile::STRIDE;
    let mut f = fixture(0x7110, 7, &[(PTR, &ptr), (rec + 0xc, &[0x20, 0, 0x40, 0])], &[]);
    f.exit.eax = 0x201;
    let r = check(&moved(), &f);
    assert!(r.passed(), "{r}");
    // Another record: bytes that the original did not read.
    f.entry.eax = 8;
    assert!(!check(&moved(), &f).passed());
}

#[test]
fn a_whole_table_of_unknown_bytes_is_written() {
    let one: &[u8] = &[0];
    let writes: Vec<_> = (0..100).map(|i| (TABLE + i * Projectile::STRIDE + 2, one)).collect();
    let mut f = fixture(0x7114, 0, &[(PTR, &TABLE.to_le_bytes())], &writes);
    assert!(check(&moved(), &f).passed());
    f.writes.pop();
    let r = check(&moved(), &f);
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
    fixture(0x7118, at, &reads, &writes)
}

#[test]
fn a_records_address_in_a_register_places_the_block() {
    let at = TABLE + 3 * Projectile::STRIDE;
    let f = walk_fixture(at);
    let r = check(&moved(), &f);
    assert!(r.passed(), "{r}");
    // With the pointer known, the address is in the block it points to.
    let mut known = f.clone();
    known.reads.push((PTR, TABLE.to_le_bytes().to_vec()));
    assert!(check(&moved(), &known).passed());
    // A wrong step is seen.
    let mut bad = f;
    bad.writes[0].1[0] = 0x12;
    let r = check(&moved(), &bad);
    assert_eq!(r.writes, [(at + 8, vec![0x12], vec![Some(0x11)])], "{r}");
    // And addresses go back to registers.
    let mut f = fixture(0x7124, at, &[], &[]);
    f.exit.eax = at + Projectile::STRIDE;
    assert!(check(&moved(), &f).passed());
}

#[test]
fn a_block_that_is_allocated_or_changed_in_memory_carries_over() {
    let ptr = TABLE.to_le_bytes();
    let rec = TABLE + 0x38;
    let f = fixture(0x7128, 0, &[(PTR, &ptr)], &[(rec + 2, &[5, 6, 7])]);
    let r = check(&moved(), &f);
    assert!(r.passed(), "{r}");
}

#[test]
fn a_byte_that_export_forgets_is_named() {
    let mut empty = moved();
    empty.trial.forgets = Some(0x24);
    let e = std::panic::catch_unwind(|| check(&empty, &walk_fixture(TABLE))).expect_err("stopped");
    let e = e.downcast_ref::<String>().expect("a message");
    assert!(e.contains("`projectiles.records` record 0 dword_24 +0x24"), "{e}");
}

#[test]
fn a_port_that_still_uses_the_table_in_memory_fails() {
    let f = Fixture { addr: 0x46e4ca, ..walk_fixture(TABLE) };
    assert!(check(&State::default(), &f).passed(), "not moved: the port as it is");
    // Its block has no known address here; with the pointer in the read set it is an error.
    let mut f = f;
    f.reads.push((PTR, TABLE.to_le_bytes().to_vec()));
    let r = check(&moved(), &f);
    assert!(r.writes.is_empty() && r.moved.len() == 2 && r.moved[0].contains("`projectiles.records`"), "{r}");
}

// ---------------------------------------------------------------- the recorded fixtures

thread_local! {
    static CALL: RefCell<Fixture> = RefCell::default();
}

/// Does what the original did, by the fixture: moved state in the struct, the rest in memory.
fn as_recorded(ctx: &mut Ctx, regs: &mut Regs) {
    let f = CALL.take();
    // The record's address is in EAX wherever the pointer to the table is not read.
    let _ = ctx.reference(regs.eax, &[FIELD]);
    for (a, bytes) in &f.writes {
        for (i, &b) in bytes.iter().enumerate() {
            let a = a + i as u32;
            match ctx.reference(a, &[FIELD, "rng.seed"]) {
                Ref::In("rng.seed", at) => {
                    let seed = &mut ctx.state_mut().rng.seed;
                    let mut v = seed.to_le_bytes();
                    v[at as usize] = b;
                    *seed = u32::from_le_bytes(v);
                }
                Ref::In(_, at) => {
                    ctx.state_mut().trial.records[(at / 0x38) as usize][(at % 0x38) as usize] = b;
                }
                Ref::Raw(_) => ctx.wr8(a, b),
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

/// The calls of `dir` with the table in a struct: as the original made them, with a port of the trial, and
/// refused as the port of today makes them.
fn recorded_calls(dir: &std::path::Path) -> [usize; 3] {
    const TRIAL: [(u32, u32); 5] =
        [(0x46fe9a, 0x7110), (0x46e00a, 0x7114), (0x46e4ca, 0x7118), (0x46dfa0, 0x711c), (0x46dfba, 0x7120)];
    let mut sum = [0; 3];
    for file in std::fs::read_dir(dir).unwrap() {
        let file = file.unwrap().path();
        let f = Fixture::from_bytes(&std::fs::read(&file).unwrap()).unwrap();
        let touches = |lo: u32, n: u32| {
            f.reads.iter().chain(&f.writes).any(|(a, v)| *a < lo + n && a + v.len() as u32 > lo)
        };
        if let Some((_, p)) = TRIAL.iter().find(|t| t.0 == f.addr) {
            let r = check(&moved(), &Fixture { addr: *p, ..f.clone() });
            assert!(r.passed(), "{}: {r}", file.display());
            sum[1] += 1;
        }
        if !touches(RECORDED, LEN) {
            continue;
        }
        let port = port::find(f.addr).expect("ported");
        let recorded = Port { name: "as recorded", clobbers: &[], resumable: false, call: as_recorded, ..*port };
        for fill in FILLS {
            CALL.set(f.clone());
            let (r, _) = run_once(&moved(), &recorded, &f, &Options::default(), fill);
            assert!(r.passed(), "{}: {r}", file.display());
        }
        sum[0] += 1;
        if touches(PTR, 4) {
            let r = check(&moved(), &f);
            assert!(r.moved.iter().any(|e| e.contains("the old place")), "{}: {r}", file.display());
            sum[2] += 1;
        }
    }
    sum
}

/// `RL_FIXTURES=dir cargo test --release -p rl-game recorded_calls -- --ignored --nocapture`.
#[test]
#[ignore = "needs the local fixtures (RL_FIXTURES)"]
fn recorded_calls_with_the_projectiles_in_a_struct() {
    let dirs = std::fs::read_dir(std::env::var_os("RL_FIXTURES").expect("RL_FIXTURES")).unwrap();
    let dirs = std::sync::Mutex::new(dirs);
    let work = || {
        let mut sum = [0; 3];
        loop {
            let Some(d) = dirs.lock().unwrap().next() else { return sum };
            sum.iter_mut().zip(recorded_calls(&d.unwrap().path())).for_each(|(a, b)| *a += b);
        }
    };
    let mut sum = [0; 3];
    std::thread::scope(|s| {
        for t in [0; 8].map(|_| s.spawn(work)) {
            sum.iter_mut().zip(t.join().expect("no failure")).for_each(|(a, b)| *a += b);
        }
    });
    let [through, ported, old] = sum;
    println!("{through} calls through the struct, {ported} with a port of the trial, {old} refused at the old place");
    assert!(through > 0 && ported > 0 && old > 0);
}
