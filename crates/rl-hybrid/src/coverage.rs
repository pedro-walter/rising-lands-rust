//! Guest code coverage (`RL_COVERAGE=out.csv`, P2-06): every basic block of `.text` the emulator
//! executed, with its size and how often it ran. `rl-tool coverage` rolls the blocks up per
//! function of `inventory/functions.csv`.
//!
//! A block that starts at the entry of a function with a native port installed is not counted:
//! the port's hook runs instead of it, so no emulated code of that function ran.

use crate::machine::Uc;
use std::collections::HashMap;
use std::io::Write;
use std::path::PathBuf;

/// The game's code: `.text` of the reference build (`docs/re/EMULATION.md`).
pub const TEXT: (u32, u32) = (0x401000, 0x494000);

pub struct Coverage {
    pub out: PathBuf,
    /// Block address -> (size, executions).
    pub blocks: HashMap<u32, (u32, u64)>,
}

impl Coverage {
    /// `block,size,count` lines, in address order.
    pub fn csv(&self) -> String {
        let mut v: Vec<_> = self.blocks.iter().collect();
        v.sort_unstable();
        let mut s = String::from("block,size,count\n");
        for (a, (n, c)) in v {
            s += &format!("{a:#x},{n},{c}\n");
        }
        s
    }

    pub fn write(&self) -> std::io::Result<()> {
        if let Some(d) = self.out.parent().filter(|d| !d.as_os_str().is_empty()) {
            std::fs::create_dir_all(d)?;
        }
        std::fs::File::create(&self.out)?.write_all(self.csv().as_bytes())
    }
}

impl Drop for Coverage {
    fn drop(&mut self) {
        if self.out.as_os_str().is_empty() {
            return;
        }
        if let Err(e) = self.write() {
            eprintln!("RL_COVERAGE: {}: {e}", self.out.display());
        }
    }
}

/// Adds the block hook. Call after the native hooks are installed.
pub fn install(uc: &mut Uc, out: PathBuf) -> Result<(), String> {
    uc.get_data_mut().coverage = Some(Box::new(Coverage { out, blocks: HashMap::new() }));
    uc.add_block_hook(TEXT.0 as u64, TEXT.1 as u64 - 1, |uc, addr, size| {
        let addr = addr as u32;
        let s = uc.get_data_mut();
        if s.natives.get(addr).is_some() {
            return;
        }
        if let Some(c) = s.coverage.as_mut() {
            let e = c.blocks.entry(addr).or_insert((size, 0));
            e.1 += 1;
        }
    })
    .map_err(|e| format!("{e:?}"))?;
    Ok(())
}

/// Writes the CSV now (it is also written when the machine is dropped).
pub fn finish(uc: &Uc) {
    if let Some(c) = uc.get_data().coverage.as_ref()
        && let Err(e) = c.write()
    {
        eprintln!("RL_COVERAGE: {}: {e}", c.out.display());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn csv_lists_blocks_in_address_order() {
        let mut c = Coverage { out: PathBuf::new(), blocks: HashMap::new() };
        c.blocks.insert(0x402000, (5, 1));
        c.blocks.insert(0x401000, (12, 3));
        assert_eq!(c.csv(), "block,size,count\n0x401000,12,3\n0x402000,5,1\n");
        c.blocks.clear();
    }

    #[test]
    fn write_creates_parent_dirs_and_lists_blocks_in_address_order() {
        let dir = std::env::temp_dir().join(format!("rl-coverage-test-{}", std::process::id()));
        let out = dir.join("nested").join("out.csv");
        let mut blocks = HashMap::new();
        blocks.insert(0x402000, (8, 3));
        blocks.insert(0x401000, (16, 1));
        let c = Coverage { out: out.clone(), blocks };
        c.write().unwrap();
        assert_eq!(std::fs::read_to_string(&out).unwrap(), "block,size,count\n0x401000,16,1\n0x402000,8,3\n");
        // Dropping rewrites the file; an empty path is skipped.
        drop(c);
        drop(Coverage { out: PathBuf::new(), blocks: HashMap::new() });
        std::fs::remove_dir_all(&dir).unwrap();
    }

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("rl-coverage-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// Runs `nop; nop; nop` at the start of `.text` once.
    fn run_nops(uc: &mut Uc) {
        uc.mem_write(TEXT.0 as u64, &[0x90, 0x90, 0x90]).unwrap();
        uc.emu_start(TEXT.0 as u64, TEXT.0 as u64 + 3, 0, 0).unwrap();
    }

    #[test]
    fn install_counts_executed_blocks_and_finish_writes_them() {
        let dir = temp_dir("install");
        let out = dir.join("sub").join("cov.csv");
        let mut uc = crate::machine::testing::bare_uc();
        install(&mut uc, out.clone()).unwrap();
        run_nops(&mut uc);
        run_nops(&mut uc);
        let (size, count) = uc.get_data().coverage.as_ref().unwrap().blocks[&TEXT.0];
        assert_eq!((size, count), (3, 2));
        finish(&uc);
        assert_eq!(std::fs::read_to_string(&out).unwrap(), "block,size,count\n0x401000,3,2\n");
        drop(uc);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn write_errors_are_reported_not_fatal() {
        let dir = temp_dir("errors");
        // The parent of the output is a regular file, so the directory cannot be created.
        let file = dir.join("file");
        std::fs::write(&file, b"x").unwrap();
        let mut uc = crate::machine::testing::bare_uc();
        install(&mut uc, file.join("cov.csv")).unwrap();
        run_nops(&mut uc);
        assert!(uc.get_data().coverage.as_ref().unwrap().write().is_err());
        finish(&uc);
        // The drop of the machine tries again and reports the same error.
        drop(uc);
        // Without a coverage, finish does nothing.
        let uc = crate::machine::testing::bare_uc();
        finish(&uc);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
