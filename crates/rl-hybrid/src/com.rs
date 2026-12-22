//! The host state of the DirectX COM objects ([`rl_host::ddraw`], [`rl_host::dsound`],
//! [`rl_host::dplay`], which ported code calls directly), and the screen snapshots.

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_primary_surface_is_snapshot_through_its_palette() {
        use crate::core::{HEAP_BASE, wr_bytes};
        use rl_host::ddraw::{Obj, Surface};
        let mut c = crate::testing::com_core();
        assert!(snapshot(&c).is_none() && snapshot_indexed(&c).is_none());
        let mem = HEAP_BASE + 0x40;
        wr_bytes(&mut c, mem, &[1, 0, 1]);
        c.com.ddraw.objs.insert(1, Obj::Surface(Surface { w: 3, h: 1, mem, palette: None, back: None, key: None }));
        c.com.ddraw.primary = Some(1);
        // No palette: black.
        assert_eq!(snapshot(&c).unwrap(), (3, 1, [0, 0, 0, 255].repeat(3)));
        let mut e = [0u8; 1024];
        e[4..8].copy_from_slice(&[10, 20, 30, 7]);
        c.com.ddraw.objs.insert(2, Obj::Palette(e));
        c.com.ddraw.objs.insert(1, Obj::Surface(Surface { w: 3, h: 1, mem, palette: Some(2), back: None, key: None }));
        let s = snapshot_indexed(&c).unwrap();
        assert_eq!((s.w, s.h, s.pixels, s.palette[0], s.palette[1]), (3, 1, vec![1, 0, 1], [0; 3], [10, 20, 30]));
        let rgba = [[10, 20, 30, 255], [0, 0, 0, 255], [10, 20, 30, 255]].concat();
        assert_eq!(snapshot(&c).unwrap(), (3, 1, rgba));
    }
}
