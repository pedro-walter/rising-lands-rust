//! DirectDraw on the host: the surfaces, the palette and the calls the game makes on them, one
//! trait method per DirectDraw method ([`DirectDraw`]), and their implementation ([`Host`]). The
//! guest's COM stubs in `rl-hybrid` use the same [`Host`], so a port and the original see the same
//! answers.
//!
//! Surfaces are 8 bits a pixel, `width` bytes a line, in guest memory ([`Mem`]). What a method
//! writes through a pointer argument (a new object, a surface description) is returned, and the
//! caller writes it to guest memory.

use crate::com::{Guest, Interface};
use crate::heap::Heap;
use rl_mem::Mem;
use std::collections::HashMap;

/// `DD_OK`.
pub const DD_OK: u32 = 0;
/// The answer to a call on something that is not a surface.
pub const NOT_A_SURFACE: u32 = 0x8876_0091;
/// `GetAttachedSurface` without a back buffer.
pub const NOT_ATTACHED: u32 = 0x8876_016a;
/// `DDSCAPS_PRIMARYSURFACE`.
const CAPS_PRIMARY: u32 = 0x200;
/// `DDSD_BACKBUFFERCOUNT`.
const DESC_BACK_BUFFERS: u32 = 0x20;

pub static DDRAW: Interface = Interface {
    name: "IDirectDraw",
    methods: &[
        ("QueryInterface", 3),
        ("AddRef", 1),
        ("Release", 1),
        ("Compact", 1),
        ("CreateClipper", 4),
        ("CreatePalette", 5),
        ("CreateSurface", 4),
        ("DuplicateSurface", 3),
        ("EnumDisplayModes", 5),
        ("EnumSurfaces", 5),
        ("FlipToGDISurface", 1),
        ("GetCaps", 3),
        ("GetDisplayMode", 2),
        ("GetFourCCCodes", 3),
        ("GetGDISurface", 2),
        ("GetMonitorFrequency", 2),
        ("GetScanLine", 2),
        ("GetVerticalBlankStatus", 2),
        ("Initialize", 2),
        ("RestoreDisplayMode", 1),
        ("SetCooperativeLevel", 3),
        ("SetDisplayMode", 4),
        ("WaitForVerticalBlank", 3),
    ],
};

pub static SURFACE: Interface = Interface {
    name: "IDirectDrawSurface",
    methods: &[
        ("QueryInterface", 3),
        ("AddRef", 1),
        ("Release", 1),
        ("AddAttachedSurface", 2),
        ("AddOverlayDirtyRect", 2),
        ("Blt", 6),
        ("BltBatch", 4),
        ("BltFast", 6),
        ("DeleteAttachedSurface", 3),
        ("EnumAttachedSurfaces", 3),
        ("EnumOverlayZOrders", 4),
        ("Flip", 3),
        ("GetAttachedSurface", 3),
        ("GetBltStatus", 2),
        ("GetCaps", 2),
        ("GetClipper", 2),
        ("GetColorKey", 3),
        ("GetDC", 2),
        ("GetFlipStatus", 2),
        ("GetOverlayPosition", 3),
        ("GetPalette", 2),
        ("GetPixelFormat", 2),
        ("GetSurfaceDesc", 2),
        ("Initialize", 3),
        ("IsLost", 1),
        ("Lock", 5),
        ("ReleaseDC", 2),
        ("Restore", 1),
        ("SetClipper", 2),
        ("SetColorKey", 3),
        ("SetOverlayPosition", 3),
        ("SetPalette", 2),
        ("Unlock", 2),
        ("UpdateOverlay", 6),
        ("UpdateOverlayDisplay", 2),
        ("UpdateOverlayZOrder", 3),
        ("GetDDInterface", 2),
        ("PageLock", 2),
        ("PageUnlock", 2),
    ],
};

pub static PALETTE: Interface = Interface {
    name: "IDirectDrawPalette",
    methods: &[
        ("QueryInterface", 3),
        ("AddRef", 1),
        ("Release", 1),
        ("GetCaps", 2),
        ("GetEntries", 5),
        ("Initialize", 4),
        ("SetEntries", 5),
    ],
};

/// A `RECT`: left, top, right, bottom.
pub type Rect = [i32; 4];

/// The fields of a `DDSURFACEDESC` that `CreateSurface` reads.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NewSurface {
    /// `dwFlags` (+4).
    pub flags: u32,
    /// `dwHeight` (+8) and `dwWidth` (+0xc); a primary surface takes the display mode's.
    pub height: u32,
    pub width: u32,
    /// `ddsCaps` (+0x68).
    pub caps: u32,
}

/// What `Lock` and `GetSurfaceDesc` say about a surface.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SurfaceDesc {
    pub width: u32,
    pub height: u32,
    pub pitch: u32,
    /// The guest address of the pixels.
    pub pixels: u32,
}

impl SurfaceDesc {
    /// The `DDSURFACEDESC` fields to write: `(offset, value)`.
    pub fn fields(&self) -> [(u32, u32); 8] {
        [
            (4, 0x1000f), // CAPS|HEIGHT|WIDTH|PITCH|PIXELFORMAT
            (8, self.height),
            (12, self.width),
            (16, self.pitch),
            (36, self.pixels),
            // DDPIXELFORMAT: 8-bit palettized.
            (72, 32),
            (76, 0x20),
            (84, 8),
        ]
    }
}

/// The DirectDraw calls a port makes, with the method's own arguments (what they point at already
/// read from guest memory) and its own result. Arguments the host ignores are left out, except
/// where a difftest can check them.
pub trait DirectDraw {
    /// `DirectDrawCreate(NULL, &object, NULL)`: the result and the object.
    fn create(&mut self, heap: &mut Heap) -> (u32, u32);
    /// `IDirectDraw::SetCooperativeLevel(window, flags)`.
    fn set_cooperative_level(&mut self, dd: u32, window: u32, flags: u32) -> u32;
    /// `IDirectDraw::SetDisplayMode(width, height, bits)`.
    fn set_display_mode(&mut self, dd: u32, width: u32, height: u32, bits: u32) -> u32;
    /// `IDirectDraw::GetDisplayMode(&desc)`: the result and the size, 8 bits a pixel.
    fn get_display_mode(&mut self, dd: u32) -> (u32, (u32, u32));
    /// `IDirectDraw::FlipToGDISurface()`.
    fn flip_to_gdi_surface(&mut self, dd: u32) -> u32;
    /// `IDirectDraw::CreateSurface(&desc, &surface, NULL)`: the result and the surface.
    fn create_surface(&mut self, heap: &mut Heap, dd: u32, desc: &NewSurface) -> (u32, u32);
    /// `IDirectDraw::CreatePalette(flags, entries, &palette, NULL)`: the result and the palette.
    fn create_palette(&mut self, heap: &mut Heap, dd: u32, flags: u32, entries: &[u8; 1024]) -> (u32, u32);
    /// `IDirectDrawSurface::IsLost()`.
    fn is_lost(&mut self, surface: u32) -> u32;
    /// `IDirectDrawSurface::Restore()`.
    fn restore(&mut self, surface: u32) -> u32;
    /// `IDirectDrawSurface::Lock(NULL, &desc, flags, NULL)`: the result, and what it describes
    /// when it succeeds.
    fn lock(&mut self, surface: u32, flags: u32) -> (u32, Option<SurfaceDesc>);
    /// `IDirectDrawSurface::Unlock(pixels)`.
    fn unlock(&mut self, surface: u32, pixels: u32) -> u32;
    /// `IDirectDrawSurface::BltFast(x, y, source, rect, flags)`: copies `rect` of `source` (all of
    /// it for `None`) to `(x, y)`, clipped to both; flag 1 skips the source's key colour.
    fn blt_fast(&mut self, surface: u32, x: u32, y: u32, source: u32, rect: Option<Rect>, flags: u32) -> u32;
    /// `IDirectDrawSurface::SetPalette(palette)`.
    fn set_palette(&mut self, surface: u32, palette: u32) -> u32;
    /// `IDirectDrawPalette::SetEntries(0, start, count, entries)`, `count` being `entries`' (four
    /// bytes each).
    fn set_entries(&mut self, palette: u32, start: u32, entries: &[u8]) -> u32;
    /// `Release()` of any DirectDraw object: the references left.
    fn release(&mut self, object: u32) -> u32;
}

/// A DirectDraw object of the game.
#[allow(clippy::large_enum_variant)] // few objects exist, and palettes are written in place
pub enum Obj {
    DDraw,
    Surface(Surface),
    Palette([u8; 1024]),
}

#[derive(Clone, Copy, Debug)]
pub struct Surface {
    pub w: u32,
    pub h: u32,
    /// The guest address of the pixels.
    pub mem: u32,
    pub palette: Option<u32>,
    pub back: Option<u32>,
    /// The source colour key.
    pub key: Option<u32>,
}

/// The DirectDraw objects by guest address, and the screen.
#[derive(Default)]
pub struct Objects {
    pub objs: HashMap<u32, Obj>,
    /// The display mode's width and height.
    pub display: (u32, u32),
    /// The primary surface: what the player sees.
    pub primary: Option<u32>,
    /// Blits to the primary surface so far.
    pub frames_presented: u64,
}

impl Objects {
    pub fn surface(&self, obj: u32) -> Option<&Surface> {
        match self.objs.get(&obj)? {
            Obj::Surface(s) => Some(s),
            _ => None,
        }
    }

    fn surface_mut(&mut self, obj: u32) -> Option<&mut Surface> {
        match self.objs.get_mut(&obj)? {
            Obj::Surface(s) => Some(s),
            _ => None,
        }
    }

    /// The primary surface and the entries of its palette (`None`: none attached).
    pub fn screen(&self) -> Option<(&Surface, Option<&[u8; 1024]>)> {
        let s = self.surface(self.primary?)?;
        let palette = match s.palette.and_then(|p| self.objs.get(&p)) {
            Some(Obj::Palette(e)) => Some(e),
            _ => None,
        };
        Some((s, palette))
    }

    /// Counts a blit to the primary surface.
    fn note_present(&mut self, surface: u32) {
        if self.primary == Some(surface) {
            self.frames_presented += 1;
        }
    }
}

/// [`DirectDraw`] on the host, over guest memory.
pub struct Host<'a, M: Mem> {
    pub objects: &'a mut Objects,
    pub guest: Guest<'a, M>,
}

/// `(x, y, w, h)` of `rect` clipped to a `w` by `h` surface.
fn clip(rect: Option<Rect>, w: u32, h: u32) -> (u32, u32, u32, u32) {
    let Some([l, t, r, b]) = rect else { return (0, 0, w, h) };
    let (l, t) = (l.clamp(0, w as i32), t.clamp(0, h as i32));
    let (r, b) = (r.clamp(l, w as i32), b.clamp(t, h as i32));
    (l as u32, t as u32, (r - l) as u32, (b - t) as u32)
}

impl<M: Mem> Host<'_, M> {
    fn new_surface(&mut self, heap: &mut Heap, w: u32, h: u32, caps: u32) -> u32 {
        let mem = heap.alloc(w * h);
        let s = self.guest.new_object(heap, &SURFACE);
        self.objects.objs.insert(s, Obj::Surface(Surface { w, h, mem, palette: None, back: None, key: None }));
        if std::env::var_os("RL_LOG_SURF").is_some() {
            eprintln!("[surf] {w}x{h} caps={caps:#x} mem={mem:#x}");
        }
        s
    }

    /// Copies the rectangle `(x, y, w, h)` of `src` to `at` of `dst`, clipped to `dst`, skipping
    /// the pixels of colour `key`.
    fn copy(&mut self, dst: &Surface, at: (u32, u32), src: &Surface, rect: (u32, u32, u32, u32), key: Option<u32>) {
        let (sx, sy, w, h) = rect;
        let w = w.min(dst.w.saturating_sub(at.0)) as usize;
        let h = h.min(dst.h.saturating_sub(at.1));
        let (mut line, mut under) = (vec![0u8; w], vec![0u8; w]);
        let mem = &mut self.guest.get().mem;
        for row in 0..h {
            mem.rd_bytes(src.mem + (sy + row) * src.w + sx, &mut line);
            let to = dst.mem + (at.1 + row) * dst.w + at.0;
            if let Some(key) = key {
                mem.rd_bytes(to, &mut under);
                for (s, d) in line.iter_mut().zip(&under) {
                    if *s as u32 == key {
                        *s = *d;
                    }
                }
            }
            mem.wr_bytes(to, &line);
        }
    }

    /// `IDirectDrawSurface::GetSurfaceDesc(&desc)`, as [`DirectDraw::lock`].
    pub fn surface_desc(&mut self, surface: u32) -> (u32, Option<SurfaceDesc>) {
        match self.objects.surface(surface) {
            Some(s) => (DD_OK, Some(SurfaceDesc { width: s.w, height: s.h, pitch: s.w, pixels: s.mem })),
            None => (NOT_A_SURFACE, None),
        }
    }

    /// `IDirectDrawSurface::GetAttachedSurface(caps, &surface)`: the result and the back buffer.
    pub fn attached_surface(&mut self, surface: u32) -> (u32, Option<u32>) {
        match self.objects.surface(surface).and_then(|s| s.back) {
            Some(b) => (DD_OK, Some(b)),
            None => (NOT_ATTACHED, None),
        }
    }

    /// `IDirectDrawSurface::SetColorKey(flags, key)` (`None`: none), a single colour.
    pub fn set_color_key(&mut self, surface: u32, key: Option<u32>) -> u32 {
        if let Some(s) = self.objects.surface_mut(surface) {
            s.key = key;
        }
        DD_OK
    }

    /// `IDirectDrawSurface::Blt` with `DDBLT_COLORFILL`.
    pub fn fill(&mut self, surface: u32, rect: Option<Rect>, colour: u8) -> u32 {
        let Some(&dst) = self.objects.surface(surface) else { return NOT_A_SURFACE };
        let (x, y, w, h) = clip(rect, dst.w, dst.h);
        let line = vec![colour; w as usize];
        let mem = &mut self.guest.get().mem;
        for row in 0..h {
            mem.wr_bytes(dst.mem + (y + row) * dst.w + x, &line);
        }
        self.objects.note_present(surface);
        DD_OK
    }

    /// `IDirectDrawSurface::Blt(to, source, from, flags, NULL)` (source 0: nothing to copy). Not
    /// stretched; `keyed` skips the source's key colour.
    pub fn blt(&mut self, surface: u32, to: Option<Rect>, source: u32, from: Option<Rect>, keyed: bool) -> u32 {
        let Some(&dst) = self.objects.surface(surface) else { return NOT_A_SURFACE };
        if source != 0 {
            let Some(&src) = self.objects.surface(source) else { return NOT_A_SURFACE };
            let (x, y, ..) = clip(to, dst.w, dst.h);
            let key = if keyed { src.key } else { None };
            self.copy(&dst, (x, y), &src, clip(from, src.w, src.h), key);
        }
        self.objects.note_present(surface);
        DD_OK
    }

    /// `IDirectDrawSurface::Flip(NULL, flags)`: shows the back buffer.
    pub fn flip(&mut self, surface: u32) -> u32 {
        let dst = self.objects.surface(surface).copied();
        if let Some(dst) = dst
            && let Some(&src) = dst.back.and_then(|b| self.objects.surface(b))
        {
            self.copy(&dst, (0, 0), &src, (0, 0, dst.w, dst.h), None);
        }
        self.objects.note_present(surface);
        DD_OK
    }
}

impl<M: Mem> DirectDraw for Host<'_, M> {
    fn create(&mut self, heap: &mut Heap) -> (u32, u32) {
        let dd = self.guest.new_object(heap, &DDRAW);
        self.objects.objs.insert(dd, Obj::DDraw);
        (DD_OK, dd)
    }

    fn set_cooperative_level(&mut self, _dd: u32, _window: u32, _flags: u32) -> u32 {
        DD_OK
    }

    fn set_display_mode(&mut self, _dd: u32, width: u32, height: u32, _bits: u32) -> u32 {
        self.objects.display = (width, height);
        DD_OK
    }

    fn get_display_mode(&mut self, _dd: u32) -> (u32, (u32, u32)) {
        (DD_OK, self.objects.display)
    }

    fn flip_to_gdi_surface(&mut self, _dd: u32) -> u32 {
        DD_OK
    }

    fn create_surface(&mut self, heap: &mut Heap, _dd: u32, desc: &NewSurface) -> (u32, u32) {
        let primary = desc.caps & CAPS_PRIMARY != 0;
        let (w, h) = if primary { self.objects.display } else { (desc.width, desc.height) };
        let s = self.new_surface(heap, w, h, desc.caps);
        if primary {
            self.objects.primary = Some(s);
            if desc.flags & DESC_BACK_BUFFERS != 0 {
                let back = self.new_surface(heap, w, h, desc.caps);
                if let Some(p) = self.objects.surface_mut(s) {
                    p.back = Some(back);
                }
            }
        }
        (DD_OK, s)
    }

    fn create_palette(&mut self, heap: &mut Heap, _dd: u32, _flags: u32, entries: &[u8; 1024]) -> (u32, u32) {
        let p = self.guest.new_object(heap, &PALETTE);
        self.objects.objs.insert(p, Obj::Palette(*entries));
        (DD_OK, p)
    }

    /// Surfaces are never lost.
    fn is_lost(&mut self, _surface: u32) -> u32 {
        DD_OK
    }

    fn restore(&mut self, _surface: u32) -> u32 {
        DD_OK
    }

    fn lock(&mut self, surface: u32, _flags: u32) -> (u32, Option<SurfaceDesc>) {
        self.surface_desc(surface)
    }

    fn unlock(&mut self, _surface: u32, _pixels: u32) -> u32 {
        DD_OK
    }

    fn blt_fast(&mut self, surface: u32, x: u32, y: u32, source: u32, rect: Option<Rect>, flags: u32) -> u32 {
        let Some(&src) = self.objects.surface(source) else { return NOT_A_SURFACE };
        if let Some(&dst) = self.objects.surface(surface) {
            let key = if flags & 1 != 0 { src.key } else { None };
            self.copy(&dst, (x, y), &src, clip(rect, src.w, src.h), key);
        }
        self.objects.note_present(surface);
        DD_OK
    }

    fn set_palette(&mut self, surface: u32, palette: u32) -> u32 {
        if let Some(s) = self.objects.surface_mut(surface) {
            s.palette = Some(palette);
        }
        DD_OK
    }

    fn set_entries(&mut self, palette: u32, start: u32, entries: &[u8]) -> u32 {
        if let Some(Obj::Palette(e)) = self.objects.objs.get_mut(&palette) {
            let start = (start as usize * 4).min(e.len());
            let n = entries.len().min(e.len() - start);
            e[start..start + n].copy_from_slice(&entries[..n]);
        }
        DD_OK
    }

    fn release(&mut self, object: u32) -> u32 {
        self.guest.get().table.release(object)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::com::Table;
    use rl_mem::Flat;

    /// A machine's worth of DirectDraw: run `f` on a host and its heap.
    struct Rig {
        objects: Objects,
        com: Table,
        mem: Flat,
        heap: Heap,
    }

    impl Rig {
        fn new() -> Rig {
            Rig { objects: Objects::default(), com: Table::default(), mem: Flat::new(), heap: Heap::default() }
        }

        fn run<R>(&mut self, f: impl FnOnce(&mut Host<'_, &mut Flat>, &mut Heap) -> R) -> R {
            let guest = Guest::new(&mut self.com, &mut self.mem);
            let mut h = Host { objects: &mut self.objects, guest };
            f(&mut h, &mut self.heap)
        }

        fn surface(&mut self, width: u32, height: u32) -> u32 {
            self.run(|h, heap| h.create_surface(heap, 0, &NewSurface { flags: 7, height, width, caps: 0x840 }).1)
        }

        /// Pixel (`x`, `y`) of `s`'s address.
        fn at(&self, s: u32, x: u32, y: u32) -> u32 {
            let s = self.objects.surface(s).unwrap();
            s.mem + y * s.w + x
        }

        fn row(&self, s: u32, y: u32) -> Vec<u8> {
            let mut v = vec![0; self.objects.surface(s).unwrap().w as usize];
            self.mem.rd_bytes(self.at(s, 0, y), &mut v);
            v
        }
    }

    #[test]
    fn slots_follow_the_interfaces() {
        assert_eq!(DDRAW.slot("FlipToGDISurface"), Some(0x28));
        assert_eq!(DDRAW.slot("SetDisplayMode"), Some(0x54));
        assert_eq!((SURFACE.slot("BltFast"), SURFACE.slot("Unlock")), (Some(0x1c), Some(0x80)));
        assert_eq!(PALETTE.slot("SetEntries"), Some(0x18));
    }

    #[test]
    fn the_primary_surface_takes_the_display_mode_and_shows_its_palette() {
        let mut r = Rig::new();
        assert!(r.objects.screen().is_none());
        let (dd, prim, back, pal) = r.run(|h, heap| {
            let (ok, dd) = h.create(heap);
            assert_eq!(ok, DD_OK);
            assert_eq!(h.set_cooperative_level(dd, 1, 0x13), DD_OK);
            assert_eq!(h.set_display_mode(dd, 4, 2, 8), DD_OK);
            assert_eq!(h.get_display_mode(dd), (DD_OK, (4, 2)));
            assert_eq!(h.flip_to_gdi_surface(dd), DD_OK);
            let d = NewSurface { flags: 0x21, height: 9, width: 9, caps: 0x200 };
            let prim = h.create_surface(heap, dd, &d).1;
            let (ok, back) = h.attached_surface(prim);
            assert_eq!(ok, DD_OK);
            assert_eq!(h.attached_surface(dd), (NOT_ATTACHED, None));
            let pal = h.create_palette(heap, dd, 0x44, &[7; 1024]).1;
            assert_eq!(h.set_palette(prim, pal), DD_OK);
            // Only 6 of the 10 entries fit.
            assert_eq!(h.set_entries(pal, 250, &[1; 40]), DD_OK);
            assert_eq!(h.set_entries(pal, 300, &[2; 4]), DD_OK);
            (dd, prim, back.unwrap(), pal)
        });
        let (s, e) = r.objects.screen().unwrap();
        assert_eq!((s.w, s.h), (4, 2));
        let e = e.unwrap();
        assert_eq!((e[249 * 4], e[250 * 4], e[1023]), (7, 1, 1));
        assert!(matches!(r.objects.objs[&dd], Obj::DDraw) && r.objects.surface(pal).is_none());
        // Drawing on the back buffer is not a frame; the flip is.
        r.run(|h, _| assert_eq!((h.fill(back, None, 5), h.flip(prim)), (DD_OK, DD_OK)));
        assert_eq!((r.row(prim, 1), r.objects.frames_presented), (vec![5; 4], 1));
        assert_eq!(r.com.add_ref(prim), 2);
        r.run(|h, _| assert_eq!((h.release(prim), h.release(prim)), (1, 0)));
    }

    #[test]
    fn blits_clip_to_both_surfaces_and_skip_the_key() {
        let mut r = Rig::new();
        let (src, dst) = (r.surface(4, 4), r.surface(8, 8));
        for y in 0..4 {
            let a = r.at(src, 0, y);
            let v = y as u8 + 1;
            r.mem.wr_bytes(a, &[0, v, v, v]);
        }
        r.run(|h, _| {
            assert_eq!(h.fill(dst, None, 9), DD_OK);
            assert_eq!(h.blt_fast(dst, 2, 3, src, Some([1, 0, 3, 2]), 0x10), DD_OK);
        });
        assert_eq!(r.row(dst, 3), [9, 9, 1, 1, 9, 9, 9, 9]);
        assert_eq!(r.row(dst, 4), [9, 9, 2, 2, 9, 9, 9, 9]);
        assert_eq!(r.row(dst, 5), [9; 8]);
        r.run(|h, _| {
            assert_eq!(h.set_color_key(src, Some(0)), DD_OK);
            assert_eq!(h.blt_fast(dst, 0, 0, src, None, 1), DD_OK);
            assert_eq!(h.blt(dst, Some([4, 0, 8, 4]), src, None, true), DD_OK);
            // Over the right and bottom edges, a rectangle past the source's edges, and off it.
            assert_eq!(h.blt_fast(dst, 6, 6, src, Some([-5, -5, 100, 100]), 0), DD_OK);
            assert_eq!(h.blt_fast(dst, 0, 100, src, None, 0), DD_OK);
            assert_eq!(h.blt_fast(dst, 0, 0, src, Some([3, 3, 1, 1]), 0), DD_OK);
        });
        assert_eq!(r.row(dst, 0), [9, 1, 1, 1, 9, 1, 1, 1]);
        assert_eq!(r.row(dst, 6), [9, 9, 9, 9, 9, 9, 0, 1]);
        assert_eq!(r.row(dst, 7), [9, 9, 9, 9, 9, 9, 0, 2]);
        r.run(|h, _| {
            assert_eq!(h.blt_fast(dst, 0, 0, 0xdead, None, 0), NOT_A_SURFACE);
            assert_eq!(h.blt_fast(0xdead, 0, 0, src, None, 0), DD_OK, "the target is not checked");
            assert_eq!(h.blt(dst, None, 0xdead, None, false), NOT_A_SURFACE);
            assert_eq!(h.blt(0xdead, None, src, None, false), NOT_A_SURFACE);
            assert_eq!(h.blt(dst, None, 0, None, false), DD_OK);
            assert_eq!(h.fill(0xdead, None, 0), NOT_A_SURFACE);
            assert_eq!(h.fill(dst, Some([6, 6, 100, 100]), 0x77), DD_OK);
        });
        assert_eq!(r.row(dst, 7), [9, 9, 9, 9, 9, 9, 0x77, 0x77]);
    }

    #[test]
    fn a_lock_describes_the_pixels() {
        let mut r = Rig::new();
        let s = r.surface(16, 8);
        let mem = r.at(s, 0, 0);
        let (ok, d) = r.run(|h, _| h.lock(s, 1));
        let d = d.unwrap();
        assert_eq!((ok, d), (DD_OK, SurfaceDesc { width: 16, height: 8, pitch: 16, pixels: mem }));
        let f: HashMap<u32, u32> = d.fields().into_iter().collect();
        assert_eq!((f[&8], f[&12], f[&16], f[&36], f[&84]), (8, 16, 16, mem, 8));
        r.run(|h, _| {
            assert_eq!((h.unlock(s, mem), h.is_lost(s), h.restore(s)), (0, 0, 0));
            assert_eq!(h.lock(mem, 1), (NOT_A_SURFACE, None));
        });
    }
}
