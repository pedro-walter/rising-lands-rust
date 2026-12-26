//! Guest memory trait, backends and typed record views.
//!
//! * [`Mem`]: byte-addressed little-endian guest memory. Backends: [`Flat`] (here) and the machine's
//!   host-allocated blocks in `rl-hybrid` (`core`). `rl_game::port::Ctx` is a `Mem` too.
//! * Out-of-range policy, the same for every backend: reading memory that is not mapped gives
//!   zeros and writing there is dropped, byte by byte. An access that straddles the end of a
//!   mapped range keeps the mapped bytes. This is what `rl-emu`'s zero pages after the image make
//!   of the original's unchecked `0xffff` indices (`docs/ARCHITECTURE.md`, F03 in `docs/FIXES.md`).
//! * [`view!`] declares a record layout at a base plus stride; [`Global`] and [`Array`] name
//!   single values and arrays. The game's layouts live in `rl-game/src/layout/`.
//! * [`x86`]: arithmetic with the exact semantics of the original's instructions; [`x87`]: the FPU
//!   register stack and extended-precision arithmetic, as the reference machine runs them.

// `view!` expands to `::rl_mem::...` paths, which must also resolve inside this crate.
extern crate self as rl_mem;

pub mod flat;
pub mod pe;
pub mod view;
pub mod x86;
pub mod x87;

pub use flat::Flat;
pub use view::{Array, Beyond, Global, RecordField, Scalar, Table};

/// Declares a record view: a `Copy` struct holding the guest address of one record, with a
/// getter, a `set_` setter and an `_addr` address per field. Field types are [`Scalar`]s or
/// fixed arrays of them (`[i16; 4]`); array accessors take an element index, which is not
/// checked (the original does not check either). Fields' doc comments are kept.
///
/// ```
/// rl_mem::view! {
///     /// A record of the table at 0x401000.
///     pub Rec @ 0x40_1000, stride 0x10, count 4 {
///         kind: u8 @ 0x0,
///         tile: u16 @ 0x2,
///         words: [i16; 3] @ 0x4,
///         progress: f64 @ 0x8,
///     }
/// }
/// use rl_mem::Mem;
/// let mut m = rl_mem::Flat::new();
/// let r = Rec::at(2); // 0x401020
/// r.set_tile(&mut m, 0x1234);
/// r.set_words(&mut m, 1, -2);
/// assert_eq!((r.addr, r.tile(&m), r.words(&m, 1)), (0x40_1020, 0x1234, -2));
/// assert_eq!(m.rd16(r.tile_addr()), 0x1234);
/// assert_eq!((Rec::STRIDE, Rec::COUNT, Rec::WORDS_LEN), (0x10, 4, 3));
/// ```
///
/// `@ base` and `count` are optional. Without a base there is no `at`/`BASE`: records reached
/// through a pointer are made with `from_addr`. `offset(n)` steps by the stride.
///
/// `pub Rec @ 0x40_1000, sealed, stride 0x10, count 4 { .. }` keeps the addresses in the module of the view: `addr`,
/// `from_addr` and the fields' `.._addr` are private there. A table that is to leave the memory next is written so
/// (P6-62): the compiler finds who passes on the address of a record.
///
/// ```
/// mod m {
///     rl_mem::view! { pub Rec @ 0x40_1000, sealed, stride 4, count 2 { a: u16 @ 0x2 } }
/// }
/// let mut mem = rl_mem::Flat::new();
/// m::Rec::at(1).set_a(&mut mem, 7);
/// assert_eq!(m::Rec::at(1).a(&mem), 7);
/// ```
/// ```compile_fail,E0624
/// mod m {
///     rl_mem::view! { pub Rec @ 0x40_1000, sealed, stride 4, count 2 { a: u16 @ 0x2 } }
/// }
/// m::Rec::at(1).a_addr();
/// ```
///
/// **Records that a struct owns** (`docs/BRIDGE.md`): `pub Rec, owned RecRecord, stride 0x10 { .. }` makes the
/// struct `RecRecord` with the fields as ordinary ones, `from_bytes` and `to_bytes`, and turns `Rec` into a
/// handle, the index of a record, with the same getters and setters. These take whatever has the table
/// ([`Table`]) in the place of the memory; there are no addresses. The bytes that no field names are kept in
/// private `gap_` fields. Fields may overlap: the longest has the place, the others are bytes of it and have
/// accessors only. Offsets must be literal numbers.
///
/// A table at a fixed address, whose indices the original does not check, is written
/// `pub Rec @ 0x40_1000, owned RecRecord, stride 0x10, count 4 { .. }`, one in a block whose address is at
/// `0x40_2000` `pub Rec @ *0x40_2000, owned ..`: a handle past `count` reads and writes the memory there
/// ([`Beyond`]), as the original does, and so does an index past an array in a record. Without either both panic.
pub use rl_port_macros::view;

/// Start of the exe image (`RISING.EXE` is linked at this base).
pub const IMAGE_BASE: u32 = 0x40_0000;
/// End of the image window: the zero pages after the image reach this address.
pub const IMAGE_END: u32 = 0x0180_0000;
/// The guest stack: `STACK_TOP - STACK_SIZE .. STACK_TOP`.
pub const STACK_TOP: u32 = 0x0f10_0000;
pub const STACK_SIZE: u32 = 0x0010_0000;
/// The guest heap window (`rl_host::heap` hands out addresses in it).
pub const HEAP_BASE: u32 = 0x1000_0000;
pub const HEAP_SIZE: u32 = 0x2000_0000;

/// Guest memory. Implementors provide [`Mem::rd_bytes`] and [`Mem::wr_bytes`] with the
/// out-of-range policy in the crate doc; the typed accessors are little-endian on top of them.
pub trait Mem {
    /// Fills `out` from `addr` on; unmapped bytes read as 0.
    fn rd_bytes(&self, addr: u32, out: &mut [u8]);
    /// Writes `data` at `addr` on; bytes that fall on unmapped memory are dropped.
    fn wr_bytes(&mut self, addr: u32, data: &[u8]);

    fn rd8(&self, addr: u32) -> u8 {
        let mut b = [0; 1];
        self.rd_bytes(addr, &mut b);
        b[0]
    }

    fn rd16(&self, addr: u32) -> u16 {
        let mut b = [0; 2];
        self.rd_bytes(addr, &mut b);
        u16::from_le_bytes(b)
    }

    fn rd32(&self, addr: u32) -> u32 {
        let mut b = [0; 4];
        self.rd_bytes(addr, &mut b);
        u32::from_le_bytes(b)
    }

    fn wr8(&mut self, addr: u32, v: u8) {
        self.wr_bytes(addr, &[v]);
    }

    fn wr16(&mut self, addr: u32, v: u16) {
        self.wr_bytes(addr, &v.to_le_bytes());
    }

    fn wr32(&mut self, addr: u32, v: u32) {
        self.wr_bytes(addr, &v.to_le_bytes());
    }
}

impl<M: Mem + ?Sized> Mem for &mut M {
    fn rd_bytes(&self, addr: u32, out: &mut [u8]) {
        (**self).rd_bytes(addr, out)
    }
    fn wr_bytes(&mut self, addr: u32, data: &[u8]) {
        (**self).wr_bytes(addr, data)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_accessors_are_little_endian() {
        let mut m = Flat::new();
        m.wr32(0x40_1000, 0x1122_3344);
        assert_eq!(m.rd8(0x40_1000), 0x44);
        assert_eq!(m.rd16(0x40_1001), 0x2233);
        assert_eq!(m.rd32(0x40_1000), 0x1122_3344);
        m.wr16(0x40_1002, 0xaabb);
        m.wr8(0x40_1000, 0x01);
        assert_eq!(m.rd32(0x40_1000), 0xaabb_3301);
        let mut b = [0; 3];
        m.rd_bytes(0x40_1001, &mut b);
        assert_eq!(b, [0x33, 0xbb, 0xaa]);
    }

    #[test]
    fn mut_references_are_mem() {
        fn poke(mut m: impl Mem) {
            m.wr8(0x40_0000, 7);
        }
        let mut m = Flat::new();
        poke(&mut m);
        assert_eq!(m.rd8(0x40_0000), 7);
        let d: &mut dyn Mem = &mut m;
        d.wr16(0x40_0002, 9);
        assert_eq!(d.rd16(0x40_0002), 9);
    }
}
