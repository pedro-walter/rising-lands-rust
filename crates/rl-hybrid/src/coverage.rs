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
}
