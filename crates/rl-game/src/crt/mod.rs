//! Equivalents of the Watcom C runtime routines the game code calls (`region = crt`).
//!
//! Ported: string, character and fill helpers (`string`) and the scanf engine (`scanf`). The rest of the
//! region is start-up, heap, file-handle and x87 code that goes away with the native entry point
//! (P4); `batches/P3-CRT.md` lists what was left and why.

pub mod scanf;
pub mod string;
