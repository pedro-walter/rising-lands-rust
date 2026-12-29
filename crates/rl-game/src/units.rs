//! Units (the table at [`crate::layout::units::UNITS_PTR`]).

pub mod attack_step;
pub mod building_walk;
pub mod carrier;
pub mod census;
pub mod clan_agent;
pub mod clan_stats;
pub mod cursor;
pub mod draw;
pub mod events;
pub mod footprint;
pub mod gather;
pub mod hit;
pub mod init;
pub mod kinds;
pub mod lifecycle;
pub mod line;
pub mod make_way;
pub mod map_draw;
pub mod occupants;
pub mod ops;
pub mod orders;
pub mod ranking;
pub mod records;
pub mod request;
pub mod resume;
pub mod route;
pub mod select;
pub mod spells;
pub mod squad_orders;
pub mod state;
pub mod strike;
pub mod table;
pub mod tables;
pub mod targets;
pub mod unit_step;
pub mod walk;
pub mod work;

use crate::layout::units::{UNITS_PTR, Unit, unit};
use crate::port::{Ctx, port};
use rl_mem::x86::flags;

/// The type of unit `slot` ([`Unit::kind`]). The original loads the table pointer into EAX and
/// the byte into AL, so the upper bytes of EAX hold the pointer; the flags come from its last
/// `shl` (`slot * 0x45 << 2`, the record offset).
#[port(0x442025, abi = "eax=slot:u16 -> eax, flags", check = 0x1fd0_6a96)]
pub fn kind(ctx: &mut Ctx, slot: u16) -> (u32, u32) {
    let table = UNITS_PTR.get(ctx);
    let kind = unit(ctx, slot as u32).kind(ctx);
    ((table & !0xff) | kind as u32, flags::shl32(slot as u32 * (Unit::STRIDE / 4), 2))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::port::testing::FlatBackend;

    #[test]
    fn kind_returns_the_table_pointer_high_bytes_and_the_type() {
        let mut b = FlatBackend::default();
        let mut ctx = b.ctx();
        UNITS_PTR.set(&mut ctx, 0x0062_1234);
        unit(&ctx, 2).set_kind(&mut ctx, 9);
        let (eax, fl) = kind(&mut ctx, 2);
        assert_eq!(eax, 0x0062_1209);
        assert_eq!(fl, flags::shl32(2 * 0x45, 2));
    }
}

#[cfg(test)]
mod map_draw_tests;

#[cfg(test)]
mod state_tests;

#[cfg(test)]
mod carrier_tests;

#[cfg(test)]
mod misc_tests;

#[cfg(test)]
mod events_tests;

#[cfg(test)]
mod lifecycle_tests;

#[cfg(test)]
mod squad_orders_tests;

#[cfg(test)]
mod building_walk_tests;

#[cfg(test)]
mod attack_step_tests;

#[cfg(test)]
mod strike_tests;

#[cfg(test)]
mod spells_tests;

#[cfg(test)]
pub(crate) mod test_world;

#[cfg(test)]
mod walk_tests;

#[cfg(test)]
mod work_tests;

#[cfg(test)]
mod footprint_tests;

#[cfg(test)]
mod unit_step_tests;
