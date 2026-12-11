//! Equivalents of the Watcom C runtime routines the game code calls (`region = crt`).
//!
//! Ported: string, character and fill helpers (`string`), the scanf engine (`scanf`), the heap
//! (`heap`: `malloc`, `free`, `realloc`), handle I/O,
//! `errno` and the current directory (`io`), the stream routines on the game's file records
//! with their buffers (`stdio`), the printf engine (`printf`), the console (`console`) and
//! `acos` and the logarithms with their x87 helpers (`x87`), division and the arctangent in
//! software (`fdiv`), the errors of mathematics (`matherr`), floating-point numbers to and from
//! text (`number`), and the program's entry point and exit (`startup`). What is not ported is
//! `retired` in `inventory/functions.csv`.

pub mod console;
pub mod fdiv;
pub mod heap;
pub mod io;
pub mod matherr;
pub mod number;
pub mod printf;
pub mod scanf;
pub mod startup;
pub mod stdio;
pub mod string;
pub mod x87;
