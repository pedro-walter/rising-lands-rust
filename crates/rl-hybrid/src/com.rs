//! The guest's side of the DirectX COM objects. DirectDraw is [`rl_host::ddraw`], DirectSound
//! [`rl_host::dsound`] and DirectPlay [`rl_host::dplay`] (its guest side is in [`crate::dplay`]),
//! which ported code calls directly.
//!
//! A COM object in the guest is a pointer to a pointer to a vtable. Each vtable
//! slot points at a `ret N` stub; the code hook in [`crate::machine`] routes the
//! call here by stub address. That guest side (`shim`) needs the emulator (feature `emu`); here are
//! the host state and the screen snapshots.

use crate::core::{Core, rd_bytes};
use rl_host::com::Table;
pub use rl_host::ddraw;
use rl_host::dsound;

#[derive(Default)]
pub struct Com {
    /// Vtables, method stubs and reference counts.
    pub table: Table,
    pub ddraw: ddraw::Objects,
    pub dsound: dsound::Objects,
    pub dplay: rl_host::dplay::Objects,
}

impl Com {
    /// The interface and method name of the stub at `addr`.
    pub fn method(&self, addr: u32) -> Option<(&'static str, &'static str)> {
        self.table.method(addr)
    }
}

#[cfg(feature = "emu")]
mod shim;
#[cfg(feature = "emu")]
pub use shim::*;

/// 8-bit indexed primary surface pixels and RGB palette returned by [`snapshot_indexed`].
pub struct IndexedSnapshot {
    pub w: u32,
    pub h: u32,
    pub pixels: Vec<u8>,
    pub palette: [[u8; 3]; 256],
}

/// The primary surface as 8-bit indexed pixels and a 256-entry RGB palette, if one exists.
pub fn snapshot_indexed(c: &Core) -> Option<IndexedSnapshot> {
    let (s, entries) = c.com.ddraw.screen()?;
    let (w, h, mem) = (s.w, s.h, s.mem);
    let entries = entries.copied().unwrap_or([0u8; 1024]);
    let pixels = rd_bytes(c, mem, (w * h) as usize);
    let mut palette = [[0u8; 3]; 256];
    let (chunks, _) = entries.as_chunks::<4>();
    for (dst, &[r, g, b, _]) in palette.iter_mut().zip(chunks) {
        *dst = [r, g, b];
    }
    Some(IndexedSnapshot { w, h, pixels, palette })
}

/// The primary surface as RGBA, if one exists.
pub fn snapshot(c: &Core) -> Option<(u32, u32, Vec<u8>)> {
    let s = snapshot_indexed(c)?;
    let mut out = Vec::with_capacity(s.pixels.len() * 4);
    for i in s.pixels {
        let [r, g, b] = s.palette[i as usize];
        out.extend_from_slice(&[r, g, b, 255]);
    }
    Some((s.w, s.h, out))
}
