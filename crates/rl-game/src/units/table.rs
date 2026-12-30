//! The unit table as an owned struct (P6-76, `docs/BRIDGE.md`). Ports use the handle [`Unit`].

use crate::bridge::{Part, Reader, Ref, Writer};
use crate::layout::units::{UNITS_PTR, Unit, UnitRecord};
use crate::port::{Ctx, Mem};
use rl_mem::{HEAP_BASE, Table};

/// The table's field in the digest's list ([`crate::digest::table`]).
pub(crate) const RECORDS: &str = "units.records";

/// The unit table.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Units {
    /// [`Unit::COUNT`] of them; none before the game has allocated them ([`crate::units::tables::alloc_tables`]).
    pub records: Vec<UnitRecord>,
    /// [`crate::units::tables::free_tables`] has freed the block, and [`UNITS_PTR`] still holds its address: a block
    /// found there is somebody else's. The records stay as they were, for ports that ask for one all the same.
    pub(crate) freed: bool,
}

impl Part for Units {
    fn fields(&self) -> &'static [&'static str] {
        if self.freed { &[] } else { &[RECORDS] }
    }

    fn size(&self, _: &str) -> u32 {
        self.records.len() as u32 * Unit::STRIDE
    }

    fn read(&mut self, _: &str, r: &mut Reader) {
        let n = r.len() / Unit::STRIDE;
        self.records.truncate(n as usize);
        (0..).zip(&mut self.records).for_each(|(i, u)| *u = UnitRecord::from_bytes(&r.bytes(i * Unit::STRIDE)));
        let more = self.records.len() as u32..n;
        self.records.extend(more.map(|i| UnitRecord::from_bytes(&r.bytes(i * Unit::STRIDE))));
    }

    fn write(&self, _: &str, w: &mut Writer) {
        (0..).zip(&self.records).for_each(|(i, u)| w.bytes(i * Unit::STRIDE, &u.to_bytes()));
    }
}

impl Table<UnitRecord> for Ctx<'_> {
    fn record(&self, index: u32) -> &UnitRecord {
        &self.state().units.records[index as usize]
    }

    fn record_mut(&mut self, index: u32) -> &mut UnitRecord {
        &mut self.state_mut().units.records[index as usize]
    }
}

/// Whether `[addr, addr + len)` touches the original's place of the table. An address there that is no handle's is read
/// and written by `Ctx::rd_beyond` and `wr_beyond`. Not by a read of [`UNITS_PTR`]: the original makes none here.
pub fn touches(ctx: &Ctx, addr: u32, len: u32) -> bool {
    let inside = |p: u32| p >= HEAP_BASE && matches!(ctx.find_field(p, &[RECORDS]), Ref::In(..));
    inside(addr) || inside(addr.wrapping_add(len - 1))
}

/// Whether `[addr, addr + len)` touches the place of the table in memory `m`. [`touches`] for
/// memory without a [`Ctx`]: the guard of the unit tests.
pub fn in_old_table<M: Mem + ?Sized>(m: &M, addr: u32, len: u32) -> bool {
    let end = addr as u64 + len as u64;
    if end <= HEAP_BASE as u64 {
        return false;
    }
    let lo = UNITS_PTR.get(m) as u64;
    lo >= HEAP_BASE as u64 && (addr as u64) < lo + (Unit::COUNT * Unit::STRIDE) as u64 && end > lo
}

#[cfg(test)]
#[path = "table_tests.rs"]
mod tests;
