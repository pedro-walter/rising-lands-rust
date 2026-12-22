use super::*;
use crate::digest::{Memory, digests};
use rl_mem::Flat;
use std::panic::{AssertUnwindSafe, catch_unwind};

const SEED: u32 = 0x497164;
/// A unit table and a research table in heap blocks, with the pointers the original keeps to them.
const UNITS: u32 = HEAP_BASE + 0x100;
const UNITS_LEN: u32 = 800 * 0x114;

fn no_heap(_: u32) -> Option<(u32, u32)> {
    None
}

fn units_block(p: u32) -> Option<(u32, u32)> {
    (p == UNITS).then_some((UNITS, UNITS + UNITS_LEN))
}

fn message(f: impl FnOnce()) -> String {
    let e = catch_unwind(AssertUnwindSafe(f)).expect_err("a panic");
    e.downcast_ref::<String>().cloned().or(e.downcast_ref::<&str>().map(|s| s.to_string())).expect("a message")
}

fn started(check: bool) -> (Bridge, Flat) {
    let (mut b, mut m) = (Bridge { check, ..Default::default() }, Flat::new());
    m.wr32(SEED, 0x1234_5678);
    assert!(b.import(&mut m, &no_heap));
    (b, m)
}

#[test]
fn the_state_goes_to_the_struct_and_back() {
    for check in [false, true] {
        let (mut b, mut m) = started(check);
        assert_eq!(b.state().rng.seed, 0x1234_5678);
        assert_eq!(m.rd32(SEED), if check { 0xa5a5_a5a5 } else { 0x1234_5678 }, "the shadow under check");
        assert!(!b.import(&mut m, &no_heap), "the struct has it already");
        b.state_mut().rng.seed = 7;
        assert!(b.export(&mut m, &no_heap));
        assert_eq!(m.rd32(SEED), 7);
        m.wr32(SEED, 9);
        assert!(!b.export(&mut m, &no_heap), "the memory has it already: a poke stays");
        b.import(&mut m, &no_heap);
        assert_eq!(b.state().rng.seed, 9);
        // Its neighbours are not touched.
        assert_eq!((m.rd32(SEED - 4), m.rd32(SEED + 4)), (0, 0));
    }
}

#[test]
fn the_struct_is_out_of_reach_while_the_memory_has_the_truth() {
    let (mut b, mut m) = started(false);
    b.export(&mut m, &no_heap);
    assert!(message(|| _ = b.state()).contains("in guest memory now"));
    assert!(message(|| b.state_mut().rng.seed = 1).contains("in guest memory now"));
}

#[test]
fn the_structs_digests_are_those_of_the_memory() {
    let (mut b, mut m) = started(true);
    b.state_mut().rng.seed = 0xdead_beef;
    let own = b.state().clone();
    b.export(&mut m, &no_heap);
    let mem = Memory::new(&m, &[]);
    let all = digests(&mem);
    assert_eq!(digests(&digest::First(&[&own, &mem])), all);
    assert_ne!(digests(&digest::First(&[&State::default(), &mem])), all);
    assert!(!own.canon(named("research.states"), &mut Vec::new()), "not moved");
}

#[test]
fn the_guard_names_who_touches_the_old_place() {
    let (mut b, mut m) = started(true);
    b.guard(SEED - 4, 4, "a read");
    b.guard(SEED + 4, 4, "a read");
    for (addr, len) in [(SEED, 1), (SEED + 3, 1), (SEED - 0x1000, 0x2000)] {
        let e = message(|| b.guard(addr, len, "a read"));
        assert!(e.contains(&format!("a read of {addr:#x}")) && e.contains("`rng.seed`"), "{e}");
    }
    b.export(&mut m, &no_heap);
    b.guard(SEED, 4, "a read");
    let (b, _) = started(false);
    b.guard(SEED, 4, "a read");
}

#[test]
fn a_write_past_the_guard_shows_at_the_next_export() {
    let (mut b, mut m) = started(true);
    m.wr8(SEED + 2, 1);
    let e = message(|| _ = b.export(&mut m, &no_heap));
    assert!(e.contains("0x497166, the old place of `rng.seed`, was written"), "{e}");
    // Without the check it is lost.
    let (mut b, mut m) = started(false);
    m.wr8(SEED + 2, 1);
    b.export(&mut m, &no_heap);
    assert_eq!(m.rd32(SEED), 0x1234_5678);
}

/// A seed's owner with a mistake.
struct Wrong {
    seed: u32,
    forgets: &'static str,
}

impl Part for Wrong {
    fn fields(&self) -> &'static [&'static str] {
        &["rng.seed"]
    }
    fn size(&self, _: &str) -> u32 {
        if self.forgets == "size" { 3 } else { 4 }
    }
    fn read(&mut self, _: &str, r: &mut Reader) {
        self.seed = match self.forgets {
            "import" => u32::from(u16::from_le_bytes(r.bytes(0))),
            "a bit" => r.u32(0) & !0x100,
            _ => r.u32(0),
        };
    }
    fn write(&self, _: &str, w: &mut Writer) {
        match self.forgets {
            "export" => w.bytes(0, &self.seed.to_le_bytes()[..3]),
            "size" => w.bytes(0, &[1, 2, 3]),
            _ => w.u32(0, self.seed),
        }
    }
}

#[test]
fn what_a_part_forgets_is_named() {
    let mut m = Flat::new();
    m.wr32(SEED, 0x0102_0304);
    let mut take = |forgets, check| {
        let mut p = Wrong { seed: 0, forgets };
        message(|| {
            import(&mut p, &m, &no_heap, check);
            export(&p, &mut m, &no_heap, check);
        })
    };
    assert_eq!(take("import", true), "bridge: import leaves out `rng.seed` +0x2");
    assert_eq!(take("a bit", true), "bridge: `rng.seed` +0x1 is 0x3 in memory and 0x2 from its struct");
    assert!(take("export", true).contains("`rng.seed` +0x3 is 0x1 in memory and 0x0 from"));
    assert_eq!(take("size", false), "bridge: `rng.seed` is smaller than its place");
    let p = Wrong { seed: 1, forgets: "export" };
    assert_eq!(message(|| export(&p, &mut m, &no_heap, true)), "bridge: export leaves out `rng.seed` +0x3");
}

/// Two fields as a larger slice has them: records in a heap block that comes and goes, and an address
/// into them, kept as a reference.
#[derive(Default, Debug, PartialEq)]
struct Units {
    records: Vec<[u8; 0x114]>,
    route: Option<Ref>,
}

impl Part for Units {
    fn fields(&self) -> &'static [&'static str] {
        &["units.records", "units.selected route"]
    }
    fn size(&self, field: &str) -> u32 {
        if field == "units.records" { self.records.len() as u32 * 0x114 } else { 4 }
    }
    fn read(&mut self, field: &str, r: &mut Reader) {
        if field == "units.records" {
            self.records = (0..r.len() / 0x114).map(|i| r.bytes(i * 0x114)).collect();
        } else {
            self.route = Some(r.reference(0, &["units.records"]));
        }
    }
    fn write(&self, field: &str, w: &mut Writer) {
        if field == "units.records" {
            self.records.iter().enumerate().for_each(|(i, u)| w.bytes(i as u32 * 0x114, u));
        } else {
            w.reference(0, self.route.expect("read before"));
        }
    }
}

#[test]
fn records_in_a_heap_block_and_an_address_into_them_carry_over() {
    let ptr = crate::layout::units::UNITS_PTR.addr;
    let route = 0x4e0f3c;
    let mut m = Flat::new();
    m.wr32(ptr, UNITS);
    m.wr32(route, UNITS + 5 * 0x114 + 0x10);
    m.wr8(UNITS + 0x114 + 2, 7);
    let mut p = Units::default();
    import(&mut p, &m, &units_block, true);
    assert_eq!((p.records.len(), p.records[1][2]), (800, 7));
    assert_eq!(p.route, Some(Ref::In("units.records", 5 * 0x114 + 0x10)));
    p.records[799][0x113] = 9;
    p.route = Some(Ref::In("units.records", 6 * 0x114));
    export(&p, &mut m, &units_block, true);
    assert_eq!((m.rd8(UNITS + UNITS_LEN - 1), m.rd32(route)), (9, UNITS + 6 * 0x114));
    // The digest of the reference, from the struct and from the memory.
    let blocks = [(UNITS, UNITS + UNITS_LEN)];
    for name in p.fields() {
        let (mut a, mut b) = (vec![0; p.size(name) as usize], Vec::new());
        p.write(name, &mut Writer { bytes: &mut a, seen: None, to: None });
        Memory::new(&m, &blocks).canon(named(name), &mut b);
        assert_eq!(a, b, "{name}");
    }
    // The block gone, the pointer left behind: no records, and an address that is only a number.
    import(&mut p, &m, &no_heap, true);
    assert!(p.records.is_empty());
    assert_eq!(p.route, Some(Ref::Raw(UNITS + 6 * 0x114)));
    export(&p, &mut m, &no_heap, true);
    assert_eq!(m.rd32(route), UNITS + 6 * 0x114);
}

#[test]
fn a_port_gets_the_original_bytes_with_the_memory() {
    use crate::port::testing::FlatBackend;
    let mut b = FlatBackend::default();
    let mut ctx = b.ctx();
    ctx.state_mut().rng.seed = 3;
    let was = ctx.with_memory(|c| {
        let inner = c.with_memory(|c| c.rd32(SEED));
        c.wr32(SEED, 4);
        inner
    });
    assert_eq!((was, ctx.state().rng.seed), (3, 4));
    assert!(message(|| _ = ctx.with_memory(crate::rng::rand)).contains("in guest memory now"));
}
