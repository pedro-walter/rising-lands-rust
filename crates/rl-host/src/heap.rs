//! The guest heap: a first-fit allocator over a fixed range of guest addresses.
//!
//! Pointers to heap blocks end up in game memory and in save files, so the allocation order is part
//! of the exact behaviour (`docs/ARCHITECTURE.md`). Only addresses are handed out here; mapping and
//! clearing the memory is the caller's job.

use std::collections::{BTreeMap, HashMap, VecDeque};

pub use rl_mem::{HEAP_BASE, HEAP_SIZE};

pub struct Heap {
    pub next: u32,
    pub sizes: HashMap<u32, u32>,
    pub free_blocks: BTreeMap<u32, u32>,
    /// Freed blocks wait here before they can be reused: the game touches some memory after
    /// freeing it, which Windows 9x tolerated.
    pub quarantine: VecDeque<(u32, u32)>,
    pub quarantine_bytes: u64,
    /// In a difftest, what `VirtualFree` answers instead of freeing.
    pub recorded: Option<RecordedFrees>,
}

/// The original's `VirtualFree` calls, which a port's are to follow in order.
#[derive(Default)]
pub struct RecordedFrees {
    /// The calls not followed yet: the block and the result.
    pub left: VecDeque<(u32, u32)>,
    /// The port's calls that are not the original's.
    pub errors: Vec<String>,
}

impl RecordedFrees {
    fn answer(&mut self, addr: u32) -> u32 {
        match self.left.pop_front_if(|f| f.0 == addr) {
            Some((_, r)) => r,
            None => {
                self.errors.push(format!("VirtualFree({addr:#x}): not the original's next call"));
                0
            }
        }
    }
}

impl Default for Heap {
    fn default() -> Heap {
        Heap {
            next: HEAP_BASE,
            sizes: HashMap::new(),
            free_blocks: BTreeMap::new(),
            quarantine: VecDeque::new(),
            quarantine_bytes: 0,
            recorded: None,
        }
    }
}

impl Heap {
    /// The live block `[lo, hi)` that starts at `addr`.
    pub fn block(&self, addr: u32) -> Option<(u32, u32)> {
        self.sizes.get(&addr).map(|n| (addr, addr + n))
    }

    /// The size of the block [`Heap::alloc`] hands out for a request of `size` bytes (rounded up to
    /// 16, at least 16).
    pub fn block_size(size: u32) -> u32 {
        (size.max(1) + 15) & !15
    }

    /// First-fit allocation (the memory may be dirty).
    pub fn alloc(&mut self, size: u32) -> u32 {
        let size = Heap::block_size(size);
        let hit = self.free_blocks.iter().find(|(_, sz)| **sz >= size).map(|(&a, &sz)| (a, sz));
        let addr = if let Some((a, sz)) = hit {
            self.free_blocks.remove(&a);
            if sz > size {
                self.free_blocks.insert(a + size, sz - size);
            }
            a
        } else {
            let a = self.next;
            self.next = a + size;
            assert!(self.next < HEAP_BASE + HEAP_SIZE, "guest heap exhausted");
            a
        };
        self.sizes.insert(addr, size);
        addr
    }

    /// Size of the live block at `addr` (rounded up to 16 bytes).
    pub fn size(&self, addr: u32) -> Option<u32> {
        self.sizes.get(&addr).copied()
    }

    /// `GlobalFree(handle)`: frees the block (a handle is its address); always NULL, success.
    pub fn global_free(&mut self, handle: u32) -> u32 {
        self.free(handle);
        0
    }

    /// `VirtualFree(addr, 0, MEM_RELEASE)`: frees the block; always nonzero, success.
    pub fn virtual_free(&mut self, addr: u32) -> u32 {
        if let Some(r) = self.recorded.as_mut() {
            return r.answer(addr);
        }
        self.free(addr);
        1
    }

    pub fn free(&mut self, addr: u32) {
        if std::env::var_os("RL_NOFREE").is_some() {
            return;
        }
        let Some(size) = self.sizes.remove(&addr) else { return };
        self.quarantine.push_back((addr, size));
        self.quarantine_bytes += size as u64;
        // Release the oldest blocks once 64 MB are waiting.
        while self.quarantine_bytes > 64 << 20 {
            let Some((a, sz)) = self.quarantine.pop_front() else { break };
            self.quarantine_bytes -= sz as u64;
            self.release(a, sz);
        }
    }

    fn release(&mut self, addr: u32, size: u32) {
        let (mut start, mut len) = (addr, size);
        if let Some((&pa, &ps)) = self.free_blocks.range(..addr).next_back()
            && pa + ps == addr
        {
            self.free_blocks.remove(&pa);
            start = pa;
            len += ps;
        }
        if let Some(&ns) = self.free_blocks.get(&(addr + size)) {
            self.free_blocks.remove(&(addr + size));
            len += ns;
        }
        self.free_blocks.insert(start, len);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alloc_rounds_to_16_and_never_overlaps() {
        let mut s = Heap::default();
        let a = s.alloc(1);
        let b = s.alloc(17);
        let c = s.alloc(0);
        assert_eq!(a, HEAP_BASE);
        assert_eq!(b, a + 16);
        assert_eq!(c, b + 32);
        assert_eq!(s.sizes[&c], 16);
        assert_eq!(s.size(c), Some(16));
        assert_eq!(s.size(c + 1), None);
    }

    #[test]
    fn freed_blocks_are_quarantined_then_reused_and_coalesced() {
        let mut s = Heap::default();
        let (a, b, c) = (s.alloc(32), s.alloc(32), s.alloc(32));
        s.free(a);
        s.free(b);
        // Quarantined: still not reusable.
        assert_ne!(s.alloc(32), a);
        // Releasing out of order merges neighbours into one block.
        s.release(b, 32);
        s.release(a, 32);
        assert_eq!(s.free_blocks.get(&a), Some(&64));
        assert_eq!(s.alloc(64), a);
        assert!(s.free_blocks.is_empty());
        s.free(c);
        s.free(c); // double free is ignored
        assert_eq!(s.quarantine.len(), 3);
    }

    #[test]
    fn quarantine_releases_the_oldest_past_64_mib() {
        let mut s = Heap::default();
        let big: Vec<u32> = (0..3).map(|_| s.alloc(30 << 20)).collect();
        for &a in &big {
            s.free(a);
        }
        assert_eq!(s.quarantine.len(), 2);
        assert_eq!(s.free_blocks.get(&big[0]), Some(&(30 << 20)));
        assert_eq!(s.alloc(30 << 20), big[0]);
    }

    #[test]
    #[should_panic(expected = "guest heap exhausted")]
    fn running_out_of_guest_heap_is_fatal() {
        let mut s = Heap { next: HEAP_BASE + HEAP_SIZE - 32, ..Default::default() };
        s.alloc(16);
        s.alloc(16);
    }

    #[test]
    fn released_blocks_join_their_neighbours_and_recorded_frees_answer() {
        let mut h = Heap::default();
        let blocks = [h.alloc(16), h.alloc(16), h.alloc(16), h.alloc(65 << 20)];
        // The last one pushes the quarantine over 64 MB: all four are released, the second
        // before the first and third, so it joins both.
        for i in [1, 0, 2, 3] {
            assert_eq!(h.virtual_free(blocks[i]), 1);
        }
        assert!(h.quarantine.is_empty());
        assert_eq!(h.free_blocks.iter().collect::<Vec<_>>(), [(&blocks[0], &(48 + (65 << 20)))]);
        assert_eq!(h.alloc(16), blocks[0], "first fit");
        assert_eq!(h.free_blocks.iter().collect::<Vec<_>>(), [(&blocks[1], &(32 + (65 << 20)))]);

        // With recorded frees, only the original's next call is answered, and nothing is freed.
        h.recorded = Some(RecordedFrees { left: [(blocks[0], 7)].into(), errors: Vec::new() });
        assert_eq!(h.virtual_free(blocks[1]), 0);
        assert_eq!(h.virtual_free(blocks[0]), 7);
        assert_eq!(h.size(blocks[0]), Some(16));
        let r = h.recorded.unwrap();
        assert!(r.left.is_empty() && r.errors.len() == 1 && r.errors[0].contains("VirtualFree"), "{:?}", r.errors);
    }
}
