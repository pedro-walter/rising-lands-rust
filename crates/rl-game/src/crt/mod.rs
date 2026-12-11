//! Equivalents of the Watcom C runtime routines the game code calls (`region = crt`).
//!
//! Ported: string, character and fill helpers (`string`), the scanf engine (`scanf`), the heap
//! (`heap`: `malloc`, `free`, `realloc`), handle I/O,
//! `errno` and the current directory (`io`), the stream routines on the game's file records
//! with their buffers (`stdio`), the printf engine (`printf`), the console (`console`) and
//! `acos` with its x87 helpers (`x87`), and the program's entry point and exit (`startup`). What is
//! not ported is listed in `inventory/functions.csv` (`P3-CRT-cold`, or `retired`).

pub mod console;
pub mod heap;
pub mod io;
pub mod printf;
pub mod scanf;
pub mod startup;
pub mod stdio;
pub mod string;
pub mod x87;
