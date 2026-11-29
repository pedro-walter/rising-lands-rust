//! Buildings (the entity table, [`crate::layout::buildings`]).

use crate::layout::buildings::Building;
use crate::port::{Ctx, port};
use rl_mem::x86::flags;

/// The owner of building `id` ([`Building::owner`]). The original computes the record address
/// in EAX and loads the byte into AL, so the upper bytes of EAX hold the address and the flags
/// come from adding the table base. Ids are not range-checked (`0xffff` reads the zero pages).
#[port(0x41a08c, abi = "eax=id:u16 -> eax, flags", check = 0x1fd0_6a96)]
pub fn owner(ctx: &mut Ctx, id: u16) -> (u32, u32) {
    let offset = id as u32 * Building::STRIDE;
    let rec = Building::at(id as u32);
    ((rec.addr & !0xff) | rec.owner(ctx) as u32, flags::add32(offset, Building::BASE))
}
