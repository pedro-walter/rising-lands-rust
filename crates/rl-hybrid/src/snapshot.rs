//! A saved game taken between two steps, without the game noticing (P6-44): the original's save code
//! ([`rl_game::savegame::snapshot`]) runs over a [`Shadow`], which reads the core and keeps every
//! write to itself. The core is only borrowed to read, so nothing of the game can change.

use crate::core::Core;
use rl_game::bridge::{Bridge, State};
use rl_game::port::{Backend, Ctx, Fpu, Port, Regs};
use rl_game::rules::Rules;
use rl_mem::{Mem, STACK_TOP};
use std::collections::BTreeMap;

const PAGE: u32 = 0x1000;

/// What a save made now would hold, in the original's format.
pub fn take(core: &mut Core) -> Vec<u8> {
    core.with_memory(|core| {
        let mut shadow = Shadow {
            core,
            pages: BTreeMap::new(),
            bridge: Bridge::with_extra(core.bridge.extra().clone()),
            fpu: crate::flat::reset_fpu(),
            // About the size of a save.
            out: Vec::with_capacity(3 << 20),
        };
        shadow.import_state();
        // The stack is the shadow's own as well, so any address on it will do.
        rl_game::savegame::snapshot(&mut Ctx::new(&mut shadow, STACK_TOP - 0x100));
        shadow.out
    })
}

/// The core's memory with the writes of the save code over it.
struct Shadow<'a> {
    core: &'a Core,
    /// The pages written so far, by number.
    pages: BTreeMap<u32, Box<[u8; PAGE as usize]>>,
    /// Between the core's memory (which holds the truth, [`take`]) and structs of the shadow's own.
    bridge: Bridge,
    fpu: Fpu,
    out: Vec<u8>,
}

/// The parts of `n` bytes at `addr` by page: the page, where in it, and which of the bytes.
fn by_page(addr: u32, n: usize) -> impl Iterator<Item = (u32, usize, std::ops::Range<usize>)> {
    let mut done = 0;
    std::iter::from_fn(move || {
        let at = addr.wrapping_add(done as u32);
        let within = (at % PAGE) as usize;
        let len = (PAGE as usize - within).min(n - done);
        done += len;
        (len > 0).then_some((at / PAGE, within, done - len..done))
    })
}

impl Mem for Shadow<'_> {
    fn rd_bytes(&self, addr: u32, out: &mut [u8]) {
        self.core.rd_bytes(addr, out);
        for (page, within, r) in by_page(addr, out.len()) {
            if let Some(p) = self.pages.get(&page) {
                let n = r.len();
                out[r].copy_from_slice(&p[within..within + n]);
            }
        }
    }

    fn wr_bytes(&mut self, addr: u32, data: &[u8]) {
        for (page, within, r) in by_page(addr, data.len()) {
            let core = self.core;
            let p = self.pages.entry(page).or_insert_with(|| {
                let mut b = Box::new([0; PAGE as usize]);
                core.rd_bytes(page * PAGE, &mut b[..]);
                b
            });
            p[within..within + r.len()].copy_from_slice(&data[r]);
        }
    }
}

impl Backend for Shadow<'_> {
    /// The save code asks nothing of the host: its bytes go to [`Backend::capture`].
    fn host(&mut self) -> rl_host::Services<'_> {
        unreachable!("the save code called the host")
    }

    fn rules(&self) -> Rules {
        self.core.rules
    }

    /// For the name of a skirmish's save.
    fn own_texts(&mut self) -> bool {
        self.core.vfs.own_texts
    }

    fn state(&self) -> &State {
        self.bridge.state()
    }

    fn state_mut(&mut self) -> &mut State {
        self.bridge.state_mut()
    }

    fn export_state(&mut self) -> bool {
        let mut bridge = std::mem::take(&mut self.bridge);
        let core = self.core;
        let exported = bridge.export(self, &|p| core.heap.block(p));
        self.bridge = bridge;
        exported
    }

    fn import_state(&mut self) {
        let mut bridge = std::mem::take(&mut self.bridge);
        let core = self.core;
        bridge.import(self, &|p| core.heap.block(p));
        self.bridge = bridge;
    }

    fn owned_bytes(&self, addr: u32, len: usize) -> Vec<Option<u8>> {
        if !self.bridge.is_owned() {
            return Vec::new();
        }
        self.bridge.state().owned_bytes(self, &|p| self.core.heap.block(p), addr, len)
    }

    fn native(&self, addr: u32) -> Option<&'static Port> {
        rl_game::port::find(addr)
    }

    fn call_guest(&mut self, addr: u32, _regs: &mut Regs, _stack: &[u32]) -> Result<(), String> {
        Err(format!("{addr:#x} is not a port"))
    }

    fn fpu(&self) -> Fpu {
        self.fpu
    }

    fn set_fpu(&mut self, fpu: &Fpu) {
        self.fpu = *fpu;
    }

    fn capture(&mut self, buf: u32, n: u32) -> bool {
        let at = self.out.len();
        let mut out = std::mem::take(&mut self.out);
        out.resize(at + n as usize, 0);
        self.rd_bytes(buf, &mut out[at..]);
        self.out = out;
        true
    }
}
