//! Equivalents of the Watcom C runtime routines the game code calls (`region = crt`).
//!
//! Ported: string, character and fill helpers (`string`), the scanf engine (`scanf`), the heap
//! (`heap`: `malloc`, `free`, `realloc`), handle I/O,
//! `errno` and the current directory (`io`), the stream routines on the game's file records
//! with their buffers (`stdio`), the printf engine (`printf`), the console (`console`) and
//! `acos` with its x87 helpers (`x87`). The rest of the region is start-up and
//! file-buffer code that goes away with the native entry point (P4); `batches/P3-CRT.md` lists
//! what was left and why.

pub mod console;
pub mod heap;
pub mod io;
pub mod printf;
pub mod scanf;
pub mod stdio;
pub mod string;
pub mod x87;
