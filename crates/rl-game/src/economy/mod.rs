//! Economy: stockpiles ([`stock`]) and storage buildings ([`storage`]). The records are owned by [`Economy`]
//! (P6-31, `docs/BRIDGE.md`).

use crate::bridge::{Part, Reader, Writer};
use crate::layout::economy::{StockEntry, StockRecord, Storage, StorageRecord};
use crate::port::Ctx;
use rl_mem::Table;
use std::array::from_fn;

pub mod stock;
pub mod storage;

/// The fields in the digest's list ([`crate::digest::table`]).
pub(crate) const STOCK: &str = "economy.stock";
const STORAGE: &str = "economy.storage";

/// The stock and the storage figures of the four clans.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Economy {
    /// Indexed `clan * 4 + kind`.
    pub stock: [StockRecord; StockEntry::COUNT as usize],
    /// Indexed by clan.
    pub storage: [StorageRecord; Storage::COUNT as usize],
}

impl Default for Economy {
    fn default() -> Economy {
        Economy {
            stock: from_fn(|_| StockRecord::from_bytes(&[0; StockEntry::STRIDE as usize])),
            storage: from_fn(|_| StorageRecord::from_bytes(&[0; Storage::STRIDE as usize])),
        }
    }
}

impl Part for Economy {
    fn fields(&self) -> &'static [&'static str] {
        &[STOCK, STORAGE]
    }

    fn size(&self, field: &str) -> u32 {
        match field {
            STOCK => StockEntry::COUNT * StockEntry::STRIDE,
            _ => Storage::COUNT * Storage::STRIDE,
        }
    }

    fn read(&mut self, field: &str, r: &mut Reader) {
        match field {
            STOCK => self.stock = from_fn(|i| StockRecord::from_bytes(&r.bytes(i as u32 * StockEntry::STRIDE))),
            _ => self.storage = from_fn(|i| StorageRecord::from_bytes(&r.bytes(i as u32 * Storage::STRIDE))),
        }
    }

    fn write(&self, field: &str, w: &mut Writer) {
        match field {
            STOCK => (0..).zip(&self.stock).for_each(|(i, e)| w.bytes(i * StockEntry::STRIDE, &e.to_bytes())),
            _ => (0..).zip(&self.storage).for_each(|(i, s)| w.bytes(i * Storage::STRIDE, &s.to_bytes())),
        }
    }
}

impl Table<StockRecord> for Ctx<'_> {
    fn record(&self, index: u32) -> &StockRecord {
        &self.state().economy.stock[index as usize]
    }

    fn record_mut(&mut self, index: u32) -> &mut StockRecord {
        &mut self.state_mut().economy.stock[index as usize]
    }
}

impl Table<StorageRecord> for Ctx<'_> {
    fn record(&self, index: u32) -> &StorageRecord {
        &self.state().economy.storage[index as usize]
    }

    fn record_mut(&mut self, index: u32) -> &mut StorageRecord {
        &mut self.state_mut().economy.storage[index as usize]
    }
}

#[cfg(test)]
mod tests;
