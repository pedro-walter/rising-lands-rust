//! Saving and loading the table of moving records.

use crate::layout::projectiles::*;
use crate::port::{Ctx, port};
use crate::savefile;

/// Guest `0x46dfba`: reads the 100 records of 0x38 bytes from the open save file.
#[port(0x46dfba, frame = 0x8, abi = "", check = 0x328f_0627, clobbers = "eax, eflags")]
pub fn load(ctx: &mut Ctx) {
    ctx.with_memory(|ctx| {
        let base = PROJECTILES_PTR.get(ctx);
        for i in 0..PROJECTILE_COUNT {
            savefile::read(ctx, base.wrapping_add(i * Projectile::STRIDE), Projectile::STRIDE);
        }
    });
}

/// Guest `0x46dfe2`: writes the 100 records of 0x38 bytes to the open save file ([`load`]
/// reads them back).
#[port(0x46dfe2, frame = 0x8, abi = "", check = 0x328f_0627, clobbers = "eax, eflags")]
pub fn save(ctx: &mut Ctx) {
    ctx.with_memory(|ctx| {
        let base = PROJECTILES_PTR.get(ctx);
        for i in 0..PROJECTILE_COUNT {
            savefile::write(ctx, base.wrapping_add(i * Projectile::STRIDE), Projectile::STRIDE);
        }
    });
}
