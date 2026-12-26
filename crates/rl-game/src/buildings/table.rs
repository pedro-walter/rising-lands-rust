//! The buildings and the lists of what a clan's buildings can make, as owned structs (P6-63, `docs/BRIDGE.md`). Ports
//! use the handles [`Building`] and [`ClanList`].

use crate::bridge::{Part, Reader, Writer};
use crate::layout::buildings::{Building, BuildingRecord, ClanList, ClanListRecord};
use crate::port::Ctx;
use rl_mem::Table;

/// The building table: [`Building::COUNT`] records, always.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Buildings {
    pub records: Vec<BuildingRecord>,
}

/// The lists by clan and type: [`ClanList::COUNT`] records, always. A part of its own: few ports use both.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClanLists {
    pub records: Vec<ClanListRecord>,
}

macro_rules! table {
    ($part:ident, $state:ident, $handle:ident, $record:ident, $field:literal) => {
        impl Default for $part {
            fn default() -> $part {
                let empty = $record::from_bytes(&[0; $handle::STRIDE as usize]);
                $part { records: vec![empty; $handle::COUNT as usize] }
            }
        }

        impl Part for $part {
            fn fields(&self) -> &'static [&'static str] {
                &[$field]
            }

            fn size(&self, _: &str) -> u32 {
                $handle::COUNT * $handle::STRIDE
            }

            fn read(&mut self, _: &str, r: &mut Reader) {
                (0..).zip(&mut self.records).for_each(|(i, b)| *b = $record::from_bytes(&r.bytes(i * $handle::STRIDE)));
            }

            fn write(&self, _: &str, w: &mut Writer) {
                (0..).zip(&self.records).for_each(|(i, b)| w.bytes(i * $handle::STRIDE, &b.to_bytes()));
            }
        }

        impl Table<$record> for Ctx<'_> {
            fn record(&self, index: u32) -> &$record {
                &self.state().$state.records[index as usize]
            }

            fn record_mut(&mut self, index: u32) -> &mut $record {
                &mut self.state_mut().$state.records[index as usize]
            }
        }
    };
}
table!(Buildings, buildings, Building, BuildingRecord, "buildings.records");
table!(ClanLists, clan_lists, ClanList, ClanListRecord, "buildings.lists by clan");

/// The byte that the original has at `addr`, when it is one of a building's.
pub fn byte(ctx: &Ctx, addr: u32) -> Option<u8> {
    let at = addr.checked_sub(Building::BASE)?;
    Some(ctx.state().buildings.records.get((at / Building::STRIDE) as usize)?.byte((at % Building::STRIDE) as usize))
}
