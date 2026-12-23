//! A part that is moved in tests only: the projectiles' table, state in a heap block. It shows what the
//! bridge and the difftest do with such state before a subsystem depends on it. The slice that moves the
//! projectiles puts its own part in the place of this one.

use super::{Part, Reader, Writer};
use crate::layout::projectiles::Projectile;

pub(crate) const FIELD: &str = "projectiles.records";
const STRIDE: usize = Projectile::STRIDE as usize;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Trial {
    /// Not moved unless a test says so.
    pub on: bool,
    /// None while the block is not allocated.
    pub records: Vec<[u8; STRIDE]>,
    /// A mistake to make: this byte of each record is not exported.
    pub forgets: Option<usize>,
}

impl Trial {
    pub fn word(&self, i: usize, at: usize) -> u16 {
        u16::from_le_bytes([self.records[i][at], self.records[i][at + 1]])
    }

    pub fn set(&mut self, i: usize, at: usize, v: &[u8]) {
        self.records[i][at..at + v.len()].copy_from_slice(v);
    }
}

impl Part for Trial {
    fn fields(&self) -> &'static [&'static str] {
        if self.on { &[FIELD] } else { &[] }
    }

    fn size(&self, _: &str) -> u32 {
        (self.records.len() * STRIDE) as u32
    }

    fn read(&mut self, _: &str, r: &mut Reader) {
        self.records = (0..r.len() / Projectile::STRIDE).map(|i| r.bytes(i * Projectile::STRIDE)).collect();
    }

    fn write(&self, _: &str, w: &mut Writer) {
        for (i, rec) in self.records.iter().enumerate() {
            let at = i * STRIDE;
            match self.forgets {
                Some(k) => {
                    w.bytes(at as u32, &rec[..k]);
                    w.bytes((at + k + 1) as u32, &rec[k + 1..]);
                }
                None => w.bytes(at as u32, rec),
            }
        }
    }
}
