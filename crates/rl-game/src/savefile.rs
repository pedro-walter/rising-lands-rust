//! The open save file (`0x4e1d1c`) and the helpers that move bytes through it. Each helper reads or
//! writes whole bytes, as the guest wrappers at `0x458461` and `0x458476` do with `size = 1`. Those
//! two guest wrappers are not ported: their difftest finds stack residue the port does not write.

use crate::crt::stdio;
use crate::port::Ctx;
use rl_mem::Global;

/// The file handle the save and load code reads and writes; set by the open and close code.
pub const OPEN_FILE: Global<u32> = Global::new(0x4e1d1c);

/// Reads `n` bytes from the open file into `buf`. Returns the number of bytes read.
pub fn read(ctx: &mut Ctx, buf: u32, n: u32) -> u32 {
    let f = OPEN_FILE.get(ctx);
    stdio::fread(ctx, buf, 1, n, f)
}

/// Writes `n` bytes from `buf` to the open file. Returns the number of bytes written.
pub fn write(ctx: &mut Ctx, buf: u32, n: u32) -> u32 {
    let f = OPEN_FILE.get(ctx);
    stdio::fwrite(ctx, buf, 1, n, f)
}
