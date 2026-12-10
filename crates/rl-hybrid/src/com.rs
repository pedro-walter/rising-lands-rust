//! The guest's side of the DirectX COM objects. DirectDraw is [`rl_host::ddraw`], which ported code
//! calls directly; DirectSound is still here.
//!
//! A COM object in the guest is a pointer to a pointer to a vtable. Each vtable
//! slot points at a `ret N` stub; the code hook in [`crate::machine`] routes the
//! call here by stub address.

use crate::machine::*;
use rl_host::com::{Interface, Table};
pub use rl_host::ddraw;
use rl_host::ddraw::{DirectDraw, NewSurface, Rect};
use std::collections::HashMap;

#[derive(Default)]
pub struct Com {
    /// Vtables, method stubs and reference counts.
    pub table: Table,
    pub ddraw: ddraw::Objects,
    /// The DirectSound and DirectPlay objects.
    pub objs: HashMap<u32, Obj>,
    pub dplay: Option<crate::dplay::Dp>,
}

impl Com {
    /// The interface and method name of the stub at `addr`.
    pub fn method(&self, addr: u32) -> Option<(&'static str, &'static str)> {
        self.table.method(addr)
    }
}

pub enum Obj {
    DSound,
    DsBuffer { mem: u32, size: u32, primary: bool },
    DPlay,
}

static DPLAY: Interface = Interface {
    name: "IDirectPlay",
    methods: &[
        ("QueryInterface", 3),
        ("AddRef", 1),
        ("Release", 1),
        ("AddPlayerToGroup", 3),
        ("Close", 1),
        ("CreateGroup", 6),
        ("CreatePlayer", 7),
        ("DeletePlayerFromGroup", 3),
        ("DestroyGroup", 2),
        ("DestroyPlayer", 2),
        ("EnumGroupPlayers", 6),
        ("EnumGroups", 5),
        ("EnumPlayers", 5),
        ("EnumSessions", 6),
        ("GetCaps", 3),
        ("GetGroupData", 5),
        ("GetGroupName", 4),
        ("GetMessageCount", 3),
        ("GetPlayerAddress", 4),
        ("GetPlayerCaps", 4),
        ("GetPlayerData", 5),
        ("GetPlayerName", 4),
        ("GetSessionDesc", 3),
        ("Initialize", 2),
        ("Open", 3),
        ("Receive", 6),
        ("Send", 6),
        ("SetGroupData", 5),
        ("SetGroupName", 4),
        ("SetPlayerData", 5),
        ("SetPlayerName", 4),
        ("SetSessionDesc", 3),
        // IDirectPlay3
        ("AddGroupToGroup", 3),
        ("CreateGroupInGroup", 7),
        ("DeleteGroupFromGroup", 3),
        ("EnumConnections", 5),
        ("EnumGroupsInGroup", 6),
        ("GetGroupConnectionSettings", 5),
        ("InitializeConnection", 3),
        ("SecureOpen", 4),
        ("SendChatMessage", 5),
        ("SetGroupConnectionSettings", 4),
        ("StartSession", 4),
        ("GetGroupFlags", 3),
        ("GetGroupParent", 3),
        ("GetPlayerAccount", 5),
        ("GetPlayerFlags", 3),
    ],
};

static DSOUND: Interface = Interface {
    name: "IDirectSound",
    methods: &[
        ("QueryInterface", 3),
        ("AddRef", 1),
        ("Release", 1),
        ("CreateSoundBuffer", 4),
        ("GetCaps", 2),
        ("DuplicateSoundBuffer", 3),
        ("SetCooperativeLevel", 3),
        ("Compact", 1),
        ("GetSpeakerConfig", 2),
        ("SetSpeakerConfig", 2),
        ("Initialize", 2),
    ],
};

static DSBUFFER: Interface = Interface {
    name: "IDirectSoundBuffer",
    methods: &[
        ("QueryInterface", 3),
        ("AddRef", 1),
        ("Release", 1),
        ("GetCaps", 2),
        ("GetCurrentPosition", 3),
        ("GetFormat", 4),
        ("GetVolume", 2),
        ("GetPan", 2),
        ("GetFrequency", 2),
        ("GetStatus", 2),
        ("Initialize", 3),
        ("Lock", 8),
        ("Play", 4),
        ("SetCurrentPosition", 2),
        ("SetFormat", 2),
        ("SetVolume", 2),
        ("SetPan", 2),
        ("SetFrequency", 2),
        ("Stop", 1),
        ("Unlock", 5),
        ("Restore", 1),
    ],
};

fn new_object(uc: &mut Uc, iface: &'static Interface, obj: Obj) -> u32 {
    let st = uc.get_data_mut();
    let mut mem = GuestRam { ram: &mut st.ram, capture: &mut st.capture };
    let p = st.com.table.new_object(&mut mem, &mut st.heap, iface);
    st.com.objs.insert(p, obj);
    p
}

/// `DirectDrawCreate(guid, &object, NULL)`.
pub fn direct_draw_create(uc: &mut Uc, out: u32) -> u32 {
    let (mut dd, heap) = uc.get_data_mut().ddraw();
    let (r, o) = dd.create(heap);
    wr32(uc, out, o);
    r
}

pub fn new_dplay_object(uc: &mut Uc) -> u32 {
    new_object(uc, &DPLAY, Obj::DPlay)
}

pub fn direct_sound_create(uc: &mut Uc, out: u32) -> u32 {
    let o = new_object(uc, &DSOUND, Obj::DSound);
    wr32(uc, out, o);
    0
}

const DDERR_UNSUPPORTED: u32 = 0x8876_020c;
/// `DDBLT_COLORFILL` and `DDBLT_KEYSRC`.
const DDBLT_COLORFILL: u32 = 0x400;
const DDBLT_KEYSRC: u32 = 0x8000;

/// The RECT at `p`, or `None` for NULL.
fn rect_at(uc: &Uc, p: u32) -> Option<Rect> {
    (p != 0).then(|| [0, 4, 8, 12].map(|o| rd32(uc, p + o) as i32))
}

/// A DirectDraw method called from guest code: reads what its arguments point at, calls the host
/// service ported code uses ([`rl_host::ddraw`]), and writes what it answers.
fn call_ddraw(uc: &mut Uc, iface: &str, name: &str, a: &[u32; 14]) -> Option<u32> {
    let this = a[0];
    macro_rules! dd {
        () => {
            uc.get_data_mut().ddraw().0
        };
    }
    Some(match (iface, name) {
        ("IDirectDraw", "SetCooperativeLevel") => dd!().set_cooperative_level(this, a[1], a[2]),
        ("IDirectDraw", "SetDisplayMode") => dd!().set_display_mode(this, a[1], a[2], a[3]),
        ("IDirectDraw", "FlipToGDISurface") => dd!().flip_to_gdi_surface(this),
        ("IDirectDraw", "RestoreDisplayMode" | "WaitForVerticalBlank" | "GetCaps") => 0,
        ("IDirectDraw", "GetDisplayMode") => {
            let (r, (w, h)) = dd!().get_display_mode(this);
            wr32(uc, a[1] + 4, 0x2 | 0x4 | 0x1000 | 0x8000); // HEIGHT|WIDTH|PIXELFORMAT|REFRESH-ish
            wr32(uc, a[1] + 8, h);
            wr32(uc, a[1] + 12, w);
            wr32(uc, a[1] + 16, w);
            wr32(uc, a[1] + 72, 32);
            wr32(uc, a[1] + 76, 0x20);
            wr32(uc, a[1] + 84, 8);
            r
        }
        ("IDirectDraw", "CreatePalette") => {
            let mut e = [0u8; 1024];
            if a[2] != 0 {
                e.copy_from_slice(&rd_bytes(uc, a[2], 1024));
            }
            let (mut dd, heap) = uc.get_data_mut().ddraw();
            let (r, p) = dd.create_palette(heap, this, a[1], &e);
            wr32(uc, a[3], p);
            r
        }
        ("IDirectDraw", "CreateSurface") => {
            let [flags, height, width, caps] = [4, 8, 12, 104].map(|o| rd32(uc, a[1] + o));
            let (mut dd, heap) = uc.get_data_mut().ddraw();
            let (r, s) = dd.create_surface(heap, this, &NewSurface { flags, height, width, caps });
            wr32(uc, a[2], s);
            r
        }
        ("IDirectDrawSurface", "GetAttachedSurface") => {
            let (r, back) = dd!().attached_surface(this);
            if let Some(b) = back {
                wr32(uc, a[2], b);
            }
            r
        }
        ("IDirectDrawSurface", "Lock" | "GetSurfaceDesc") => {
            let lock = name == "Lock";
            let (r, desc) = if lock { dd!().lock(this, a[3]) } else { dd!().surface_desc(this) };
            let at = if lock { a[2] } else { a[1] };
            for (o, v) in desc.iter().flat_map(|d| d.fields()) {
                wr32(uc, at + o, v);
            }
            r
        }
        ("IDirectDrawSurface", "Unlock") => dd!().unlock(this, a[1]),
        ("IDirectDrawSurface", "SetPalette") => dd!().set_palette(this, a[1]),
        ("IDirectDrawSurface", "SetColorKey") => {
            // DDCOLORKEY: low, high; the game only uses single-colour keys.
            let key = (a[2] != 0).then(|| rd32(uc, a[2]));
            dd!().set_color_key(this, key)
        }
        ("IDirectDrawSurface", "IsLost") => dd!().is_lost(this),
        ("IDirectDrawSurface", "Restore") => dd!().restore(this),
        ("IDirectDrawSurface", "Blt") => {
            let to = rect_at(uc, a[1]);
            if a[4] & DDBLT_COLORFILL != 0 {
                let colour = rd32(uc, a[5] + 80) as u8;
                dd!().fill(this, to, colour)
            } else {
                let from = rect_at(uc, a[3]);
                dd!().blt(this, to, a[2], from, a[4] & DDBLT_KEYSRC != 0)
            }
        }
        ("IDirectDrawSurface", "BltFast") => {
            let rect = rect_at(uc, a[4]);
            dd!().blt_fast(this, a[1], a[2], a[3], rect, a[5])
        }
        ("IDirectDrawSurface", "Flip") => dd!().flip(this),
        ("IDirectDrawSurface", "GetDC" | "ReleaseDC") => DDERR_UNSUPPORTED,
        ("IDirectDrawPalette", "SetEntries") => {
            let data = rd_bytes(uc, a[4], a[3] as usize * 4);
            dd!().set_entries(this, a[2], &data)
        }
        ("IDirectDrawPalette", "GetEntries") => 0,
        _ => return None,
    })
}

pub fn call_method(uc: &mut Uc, addr: u32, a: &[u32; 14]) -> Option<u32> {
    let (iface, name) = uc.get_data().com.method(addr)?;
    if uc.get_data().log_calls {
        eprintln!("[com] {iface}::{name}({:#x}, {:#x}, {:#x}, {:#x}, {:#x})", a[0], a[1], a[2], a[3], a[4]);
    }
    let this = a[0];
    Some(match (iface, name) {
        (_, "AddRef") => uc.get_data_mut().com.table.add_ref(this),
        (_, "Release") => {
            let n = uc.get_data_mut().com.table.release(this);
            if n == 0 {
                // Stop and forget sound buffers so they don't keep playing or mixing.
                uc.get_data().mixer.lock().unwrap().voices.remove(&this);
                // Give back the buffer's sample memory (duplicates share it, so only when the last one goes).
                if let Some(Obj::DsBuffer { mem, .. }) = uc.get_data().com.objs.get(&this) {
                    let mem = *mem;
                    let com = &mut uc.get_data_mut().com;
                    com.objs.remove(&this);
                    let shared = com.objs.values().any(|o| matches!(o, Obj::DsBuffer { mem: m, .. } if *m == mem));
                    if !shared {
                        uc.get_data_mut().free(mem);
                    }
                }
            }
            n
        }
        ("IDirectPlay", "QueryInterface") => {
            // Any interface the game asks for is served by the same object type.
            let o = new_dplay_object(uc);
            wr32(uc, a[2], o);
            0
        }
        (_, "QueryInterface") => 0x8000_4002,
        ("IDirectPlay", m) => return crate::dplay::call_method(uc, m, a, addr),
        ("IDirectSound", "CreateSoundBuffer") => {
            let desc = a[1];
            let flags = rd32(uc, desc + 4);
            let primary = flags & 1 != 0;
            let size = if primary { 0 } else { rd32(uc, desc + 8) };
            let mem = zeroed_alloc(uc, size.max(16));
            let b = new_object(uc, &DSBUFFER, Obj::DsBuffer { mem, size, primary });
            if !primary {
                let mut v = crate::audio::Voice::new(size as usize);
                // The sound loader's hook says which bank the sound being started comes from.
                v.kind = std::mem::take(&mut uc.get_data_mut().sound_kind);
                apply_format(uc, rd32(uc, desc + 16), &mut v);
                uc.get_data().mixer.lock().unwrap().voices.insert(b, v);
            }
            wr32(uc, a[2], b);
            0
        }
        ("IDirectSound", "DuplicateSoundBuffer") => {
            let Some(Obj::DsBuffer { mem, size, primary }) = uc.get_data().com.objs.get(&a[1]).map(|o| match o {
                Obj::DsBuffer { mem, size, primary } => Obj::DsBuffer { mem: *mem, size: *size, primary: *primary },
                _ => Obj::DSound,
            }) else {
                return Some(0x8878_0000 + 0x32);
            };
            let nb = new_object(uc, &DSBUFFER, Obj::DsBuffer { mem, size, primary });
            sync_voice(uc, a[1]);
            let src = uc.get_data().mixer.lock().unwrap().voices.get(&a[1]).cloned();
            if let Some(mut v) = src {
                v.playing = false;
                v.pos = 0.0;
                uc.get_data().mixer.lock().unwrap().voices.insert(nb, v);
            }
            wr32(uc, a[2], nb);
            0
        }
        ("IDirectSound", "GetCaps") => {
            // DSCAPS: report a plain stereo 16-bit card with software buffers.
            let (size, flags) = (rd32(uc, a[1]), 0x2u32 | 0x4 | 0x8 | 0x10 | 0x20);
            wr_bytes(uc, a[1], &vec![0u8; size as usize]);
            wr32(uc, a[1], size);
            wr32(uc, a[1] + 4, flags);
            wr32(uc, a[1] + 8, 8000);
            wr32(uc, a[1] + 12, 48000);
            0
        }
        ("IDirectSound", _) => 0,
        ("IDirectSoundBuffer", "Lock") => {
            let (mem, size) = match uc.get_data().com.objs.get(&this) {
                Some(Obj::DsBuffer { mem, size, .. }) => (*mem, *size),
                _ => return Some(0x8878_0000 + 0x32),
            };
            let (off, mut bytes) = (a[1].min(size), a[2]);
            if a[7] & 2 != 0 {
                bytes = size; // DSBLOCK_ENTIREBUFFER
            }
            let first = bytes.min(size - off);
            if uc.get_data().log_calls {
                eprintln!(
                    "[com]   lock mem={mem:#x} size={size:#x} off={off:#x} bytes={bytes:#x} first={first:#x} args={:x?}",
                    &a[..8]
                );
            }
            wr32(uc, a[3], mem + off);
            wr32(uc, a[4], first);
            if a[5] != 0 {
                // Wrapped part, if any.
                let rest = bytes - first;
                wr32(uc, a[5], if rest > 0 { mem } else { 0 });
                wr32(uc, a[6], rest.min(size));
            }
            0
        }
        ("IDirectSoundBuffer", "Unlock") => {
            // Copy what the guest wrote into the mixer's private copy.
            let mem = match uc.get_data().com.objs.get(&this) {
                Some(Obj::DsBuffer { mem, .. }) => *mem,
                _ => return Some(0),
            };
            for (p, n) in [(a[1], a[2]), (a[3], a[4])] {
                if p != 0 && n != 0 {
                    let bytes = rd_bytes(uc, p, n as usize);
                    let off = (p - mem) as usize;
                    if let Some(v) = uc.get_data().mixer.lock().unwrap().voices.get_mut(&this) {
                        let end = (off + bytes.len()).min(v.data.len());
                        v.data[off..end].copy_from_slice(&bytes[..end - off]);
                    }
                }
            }
            0
        }
        ("IDirectSoundBuffer", "Play") => {
            sync_voice(uc, this);
            if let Some(v) = uc.get_data().mixer.lock().unwrap().voices.get_mut(&this) {
                v.playing = true;
                v.looping = a[3] & 1 != 0;
            }
            0
        }
        ("IDirectSoundBuffer", "Stop") => {
            if let Some(v) = uc.get_data().mixer.lock().unwrap().voices.get_mut(&this) {
                v.playing = false;
            }
            0
        }
        ("IDirectSoundBuffer", "SetCurrentPosition") => {
            if let Some(v) = uc.get_data().mixer.lock().unwrap().voices.get_mut(&this) {
                v.pos = (a[1] as usize / (v.channels as usize * v.bits as usize / 8).max(1)) as f64;
            }
            0
        }
        ("IDirectSoundBuffer", "SetVolume") => {
            if let Some(v) = uc.get_data().mixer.lock().unwrap().voices.get_mut(&this) {
                v.volume = a[1] as i32;
            }
            0
        }
        ("IDirectSoundBuffer", "SetPan") => {
            if let Some(v) = uc.get_data().mixer.lock().unwrap().voices.get_mut(&this) {
                v.pan = a[1] as i32;
            }
            0
        }
        ("IDirectSoundBuffer", "SetFrequency") => {
            if let Some(v) = uc.get_data().mixer.lock().unwrap().voices.get_mut(&this) {
                v.freq = if a[1] == 0 { None } else { Some(a[1]) };
            }
            0
        }
        ("IDirectSoundBuffer", "SetFormat") => {
            if let Some(Obj::DsBuffer { primary: false, .. }) = uc.get_data().com.objs.get(&this) {
                let mut v = uc.get_data().mixer.lock().unwrap().voices.get(&this).cloned();
                if let Some(v) = v.as_mut() {
                    apply_format(uc, a[1], v);
                }
                if let Some(v) = v {
                    uc.get_data().mixer.lock().unwrap().voices.insert(this, v);
                }
            }
            0
        }
        ("IDirectSoundBuffer", "GetStatus") => {
            sync_voice(uc, this);
            let st = match uc.get_data().mixer.lock().unwrap().voices.get(&this) {
                Some(v) if v.playing => 1 | if v.looping { 4 } else { 0 },
                _ => 0,
            };
            wr32(uc, a[1], st);
            0
        }
        ("IDirectSoundBuffer", "GetCurrentPosition") => {
            sync_voice(uc, this);
            let pos = uc
                .get_data()
                .mixer
                .lock()
                .unwrap()
                .voices
                .get(&this)
                .map_or(0, |v| v.pos as u32 * (v.channels as u32 * v.bits as u32 / 8));
            if a[1] != 0 {
                wr32(uc, a[1], pos);
            }
            if a[2] != 0 {
                wr32(uc, a[2], pos);
            }
            0
        }
        ("IDirectSoundBuffer", _) => 0,
        _ => {
            if let Some(r) = call_ddraw(uc, iface, name, a) {
                return Some(r);
            }
            eprintln!("[com] UNIMPLEMENTED {iface}::{name}({:#x}, {:#x}, {:#x}, {:#x})", a[0], a[1], a[2], a[3]);
            0x8876_0000 + 0x0b0
        }
    })
}

/// Copies a secondary buffer's guest memory into the mixer's copy. The game fills its buffers by
/// writing straight into the memory it got from `Lock` (also after `Unlock`), so `Unlock` alone
/// sees only part of the sound and speech was cut short.
fn sync_voice(uc: &mut Uc, buf: u32) {
    let (mem, size) = match uc.get_data().com.objs.get(&buf) {
        Some(Obj::DsBuffer { mem, size, primary: false }) => (*mem, *size),
        _ => return,
    };
    let bytes = rd_bytes(uc, mem, size as usize);
    if let Some(v) = uc.get_data().mixer.lock().unwrap().voices.get_mut(&buf)
        && v.data.len() == bytes.len()
    {
        v.data = bytes;
    }
}

/// Reads a WAVEFORMATEX at `fmt` into a voice.
fn apply_format(uc: &Uc, fmt: u32, v: &mut crate::audio::Voice) {
    if fmt == 0 {
        return;
    }
    let b = rd_bytes(uc, fmt, 16);
    v.channels = u16::from_le_bytes([b[2], b[3]]).max(1);
    v.rate = u32::from_le_bytes([b[4], b[5], b[6], b[7]]).max(1);
    v.bits = u16::from_le_bytes([b[14], b[15]]);
    if v.bits != 16 {
        v.bits = 8;
    }
}

/// 8-bit indexed primary surface pixels and RGB palette returned by [`snapshot_indexed`].
pub struct IndexedSnapshot {
    pub w: u32,
    pub h: u32,
    pub pixels: Vec<u8>,
    pub palette: [[u8; 3]; 256],
}

/// The primary surface as 8-bit indexed pixels and a 256-entry RGB palette, if one exists.
pub fn snapshot_indexed(uc: &mut Uc) -> Option<IndexedSnapshot> {
    let (s, entries) = uc.get_data().com.ddraw.screen()?;
    let (w, h, mem) = (s.w, s.h, s.mem);
    let entries = entries.copied().unwrap_or([0u8; 1024]);
    let pixels = rd_bytes(uc, mem, (w * h) as usize);
    let mut palette = [[0u8; 3]; 256];
    let (chunks, _) = entries.as_chunks::<4>();
    for (dst, &[r, g, b, _]) in palette.iter_mut().zip(chunks) {
        *dst = [r, g, b];
    }
    Some(IndexedSnapshot { w, h, pixels, palette })
}

/// The primary surface as RGBA, if one exists.
pub fn snapshot(uc: &mut Uc) -> Option<(u32, u32, Vec<u8>)> {
    let s = snapshot_indexed(uc)?;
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
    use crate::machine::testing::com_uc;

    /// Calls `name` on COM object `obj` through its vtable stub, the way the code hook would.
    fn call(uc: &mut Uc, obj: u32, name: &str, args: &[u32]) -> u32 {
        let vt = rd32(uc, obj);
        let stub = (0..70)
            .map(|i| rd32(uc, vt + i * 4))
            .find(|s| uc.get_data().com.method(*s).is_some_and(|m| m.1 == name))
            .unwrap_or_else(|| panic!("no method {name}"));
        let mut a = [0u32; 14];
        a[0] = obj;
        a[1..1 + args.len()].copy_from_slice(args);
        call_method(uc, stub, &a).unwrap()
    }

    fn scratch(uc: &mut Uc, n: u32) -> u32 {
        zeroed_alloc(uc, n)
    }

    fn ddraw(uc: &mut Uc) -> u32 {
        let out = scratch(uc, 4);
        assert_eq!(direct_draw_create(uc, out), 0);
        rd32(uc, out)
    }

    /// DDSURFACEDESC with the given flags, size and caps.
    fn desc(uc: &mut Uc, flags: u32, w: u32, h: u32, caps: u32) -> u32 {
        let d = scratch(uc, 108);
        wr32(uc, d + 4, flags);
        wr32(uc, d + 8, h);
        wr32(uc, d + 12, w);
        wr32(uc, d + 104, caps);
        d
    }

    fn surface(uc: &mut Uc, dd: u32, w: u32, h: u32) -> u32 {
        let (d, out) = (desc(uc, 7, w, h, 0), scratch(uc, 4));
        assert_eq!(call(uc, dd, "CreateSurface", &[d, out, 0]), 0);
        rd32(uc, out)
    }

    fn mem_of(uc: &Uc, s: u32) -> u32 {
        uc.get_data().com.ddraw.surface(s).expect("a surface").mem
    }

    #[test]
    fn vtables_are_built_once_and_stubs_pop_their_arguments() {
        let mut uc = com_uc();
        let (a, b) = (ddraw(&mut uc), ddraw(&mut uc));
        assert_ne!(a, b);
        assert_eq!(rd32(&uc, a), rd32(&uc, b), "objects of one interface share a vtable");
        let stub = rd32(&uc, rd32(&uc, a) + 3 * 4);
        assert_eq!(uc.get_data().com.method(stub), Some(("IDirectDraw", "Compact")));
        assert_eq!(rd_bytes(&uc, stub, 3), [0xc2, 4, 0], "ret 4: Compact takes only `this`");
        assert!(call_method(&mut uc, 0x1234, &[0; 14]).is_none(), "unknown stub address");
    }

    #[test]
    fn refcounts_and_unknown_interfaces() {
        let mut uc = com_uc();
        let dd = ddraw(&mut uc);
        assert_eq!(call(&mut uc, dd, "AddRef", &[]), 2);
        assert_eq!(call(&mut uc, dd, "Release", &[]), 1);
        assert_eq!(call(&mut uc, dd, "Release", &[]), 0);
        assert_eq!(call(&mut uc, dd, "Release", &[]), 0, "never goes negative");
        assert_eq!(call(&mut uc, dd, "QueryInterface", &[0, 0]), 0x8000_4002);
    }

    #[test]
    fn display_mode_is_reported_back() {
        let mut uc = com_uc();
        let dd = ddraw(&mut uc);
        assert_eq!(call(&mut uc, dd, "SetCooperativeLevel", &[0, 0]), 0);
        assert_eq!(call(&mut uc, dd, "SetDisplayMode", &[800, 600, 8]), 0);
        let d = scratch(&mut uc, 108);
        assert_eq!(call(&mut uc, dd, "GetDisplayMode", &[d]), 0);
        assert_eq!((rd32(&uc, d + 12), rd32(&uc, d + 8), rd32(&uc, d + 84)), (800, 600, 8));
        assert_eq!(uc.get_data().com.ddraw.display, (800, 600));
    }

    #[test]
    fn primary_surface_with_back_buffer_flip_and_snapshot() {
        let mut uc = com_uc();
        let dd = ddraw(&mut uc);
        call(&mut uc, dd, "SetDisplayMode", &[4, 2, 8]);
        // Palette: entry 5 = (10, 20, 30).
        let (ents, pal_out) = (scratch(&mut uc, 1024), scratch(&mut uc, 4));
        wr_bytes(&mut uc, ents + 20, &[10, 20, 30, 0]);
        assert_eq!(call(&mut uc, dd, "CreatePalette", &[0, ents, pal_out]), 0);
        let pal = rd32(&uc, pal_out);
        // Primary (caps 0x200) with a back buffer (flags 0x20).
        let (d, out) = (desc(&mut uc, 0x20, 0, 0, 0x200), scratch(&mut uc, 4));
        assert_eq!(call(&mut uc, dd, "CreateSurface", &[d, out, 0]), 0);
        let prim = rd32(&uc, out);
        assert_eq!(uc.get_data().com.ddraw.primary, Some(prim));
        assert!(snapshot(&mut uc).is_some_and(|(w, h, _)| (w, h) == (4, 2)));
        let back_out = scratch(&mut uc, 4);
        assert_eq!(call(&mut uc, prim, "GetAttachedSurface", &[0, back_out]), 0);
        let back = rd32(&uc, back_out);
        assert_eq!(call(&mut uc, back, "GetAttachedSurface", &[0, back_out]), 0x8876_016a);
        assert_eq!(call(&mut uc, prim, "SetPalette", &[pal]), 0);
        // Fill the back buffer with colour 5 (DDBLT_COLORFILL = 0x400; colour at fx+80) and flip.
        let fx = scratch(&mut uc, 100);
        wr32(&mut uc, fx + 80, 5);
        assert_eq!(call(&mut uc, back, "Blt", &[0, 0, 0, 0x400, fx]), 0);
        assert_eq!(call(&mut uc, prim, "Flip", &[0, 0]), 0);
        assert_eq!(uc.get_data().com.ddraw.frames_presented, 1);
        let (w, h, rgba) = snapshot(&mut uc).unwrap();
        assert_eq!((w, h, rgba.len()), (4, 2, 32));
        assert_eq!(&rgba[..4], &[10, 20, 30, 255]);
        assert!(call(&mut uc, prim, "IsLost", &[]) == 0 && call(&mut uc, prim, "Restore", &[]) == 0);
        assert_eq!(call(&mut uc, prim, "GetDC", &[0]), DDERR_UNSUPPORTED);
    }

    #[test]
    fn blt_honours_rects_and_colour_keys() {
        let mut uc = com_uc();
        let dd = ddraw(&mut uc);
        let (src, dst) = (surface(&mut uc, dd, 4, 4), surface(&mut uc, dd, 8, 8));
        let (sm, dm) = (mem_of(&uc, src), mem_of(&uc, dst));
        wr_bytes(&mut uc, dm, &[9; 64]);
        // Source 4x4: row r has value r+1, except column 0 which is the key colour 0.
        for r in 0..4u32 {
            wr_bytes(&mut uc, sm + r * 4, &[0, r as u8 + 1, r as u8 + 1, r as u8 + 1]);
        }
        // Plain copy of source rect (1,0)-(3,2) to dest (2,3) with BltFast.
        let rect = scratch(&mut uc, 16);
        for (i, v) in [1u32, 0, 3, 2].iter().enumerate() {
            wr32(&mut uc, rect + i as u32 * 4, *v);
        }
        assert_eq!(call(&mut uc, dst, "BltFast", &[2, 3, src, rect, 0]), 0);
        assert_eq!(rd_bytes(&uc, dm + 3 * 8 + 2, 3), [1, 1, 9]);
        assert_eq!(rd_bytes(&uc, dm + 4 * 8 + 2, 2), [2, 2]);
        // Colour-keyed copy leaves destination pixels where the source equals the key.
        let keyp = scratch(&mut uc, 8);
        wr32(&mut uc, keyp, 0);
        assert_eq!(call(&mut uc, src, "SetColorKey", &[0x8, keyp]), 0);
        assert_eq!(call(&mut uc, dst, "BltFast", &[0, 0, src, 0, 1]), 0);
        assert_eq!(rd_bytes(&uc, dm, 4), [9, 1, 1, 1], "the key pixel is skipped");
        // Blt with DDBLT_KEYSRC (0x8000) behaves the same; clipped at the destination edge.
        assert_eq!(call(&mut uc, dst, "Blt", &[0, src, 0, 0x8000, 0]), 0);
        assert_eq!(rd_bytes(&uc, dm, 4), [9, 1, 1, 1]);
        assert_eq!(call(&mut uc, dst, "BltFast", &[6, 6, src, 0, 0]), 0, "overhang is clipped, not an error");
        // Blt from a missing source is an error; colour-fill on a rect.
        assert_eq!(call(&mut uc, dst, "Blt", &[0, 0xdead, 0, 0, 0]), 0x8876_0091);
        wr32(&mut uc, rect, 6);
        wr32(&mut uc, rect + 4, 6);
        wr32(&mut uc, rect + 8, 100);
        wr32(&mut uc, rect + 12, 100);
        let fx = scratch(&mut uc, 100);
        wr32(&mut uc, fx + 80, 0x77);
        call(&mut uc, dst, "Blt", &[rect, 0, 0, 0x400, fx]);
        assert_eq!(rd_bytes(&uc, dm + 7 * 8 + 6, 2), [0x77, 0x77]);
        assert_eq!(rd_bytes(&uc, dm + 5 * 8 + 6, 2), [9, 9], "row above the rect untouched");
    }

    #[test]
    fn lock_and_get_surface_desc_expose_the_pixel_memory() {
        let mut uc = com_uc();
        let dd = ddraw(&mut uc);
        let s = surface(&mut uc, dd, 16, 8);
        let d = scratch(&mut uc, 108);
        assert_eq!(call(&mut uc, s, "Lock", &[0, d, 0, 0]), 0);
        assert_eq!((rd32(&uc, d + 12), rd32(&uc, d + 8), rd32(&uc, d + 16)), (16, 8, 16));
        assert_eq!(rd32(&uc, d + 36), mem_of(&uc, s));
        assert_eq!(call(&mut uc, s, "Unlock", &[0]), 0);
        let d2 = scratch(&mut uc, 108);
        assert_eq!(call(&mut uc, s, "GetSurfaceDesc", &[d2]), 0);
        assert_eq!(rd32(&uc, d2 + 84), 8);
        let pal_out = scratch(&mut uc, 4);
        assert_eq!(call(&mut uc, dd, "CreatePalette", &[0, 0, pal_out]), 0);
        let pal = rd32(&uc, pal_out);
        // SetEntries(start=250, count=10): only 6 fit.
        let src = scratch(&mut uc, 40);
        wr_bytes(&mut uc, src, &[1; 40]);
        assert_eq!(call(&mut uc, pal, "SetEntries", &[0, 250, 10, src]), 0);
        match &uc.get_data().com.ddraw.objs[&pal] {
            ddraw::Obj::Palette(e) => assert_eq!((e[250 * 4], e[255 * 4], e[0]), (1, 1, 0)),
            _ => panic!(),
        }
        assert_eq!(call(&mut uc, s, "GetDC", &[0]), DDERR_UNSUPPORTED);
        // Unknown object handles give DDERR_INVALIDOBJECT-style errors; unimplemented methods give a code.
        assert_eq!(call(&mut uc, dd, "Compact", &[]), 0x8876_0000 + 0x0b0);
    }

    #[test]
    fn surface_lookup_failures() {
        let mut uc = com_uc();
        let dd = ddraw(&mut uc);
        let s = surface(&mut uc, dd, 4, 4);
        uc.get_data_mut().com.ddraw.objs.remove(&s);
        let d = scratch(&mut uc, 108);
        assert_eq!(call(&mut uc, s, "Lock", &[0, d, 0, 0]), 0x8876_0091);
    }

    fn wave_format(uc: &mut Uc, channels: u16, rate: u32, bits: u16) -> u32 {
        let f = scratch(uc, 16);
        wr_bytes(uc, f + 2, &channels.to_le_bytes());
        wr32(uc, f + 4, rate);
        wr_bytes(uc, f + 14, &bits.to_le_bytes());
        f
    }

    fn dsound_buffer(uc: &mut Uc, ds: u32, size: u32, fmt: u32) -> u32 {
        let (d, out) = (scratch(uc, 32), scratch(uc, 4));
        wr32(uc, d + 8, size);
        wr32(uc, d + 16, fmt);
        assert_eq!(call(uc, ds, "CreateSoundBuffer", &[d, out, 0]), 0);
        rd32(uc, out)
    }

    fn dsound(uc: &mut Uc) -> u32 {
        let out = scratch(uc, 4);
        assert_eq!(direct_sound_create(uc, out), 0);
        rd32(uc, out)
    }

    #[test]
    fn new_buffers_take_the_kind_of_the_sound_being_loaded_and_duplicates_keep_it() {
        use crate::audio::Kind;
        let mut uc = com_uc();
        let ds = dsound(&mut uc);
        let fmt = wave_format(&mut uc, 1, 22050, 8);
        let plain = dsound_buffer(&mut uc, ds, 16, fmt);
        uc.get_data_mut().sound_kind = Kind::Hammer;
        let hammer = dsound_buffer(&mut uc, ds, 16, fmt);
        assert_eq!(uc.get_data().sound_kind, Kind::Effect, "the hook's kind is used up by one buffer");
        let again = dsound_buffer(&mut uc, ds, 16, fmt);
        let out = scratch(&mut uc, 4);
        assert_eq!(call(&mut uc, ds, "DuplicateSoundBuffer", &[hammer, out]), 0);
        let dup = rd32(&uc, out);
        let m = uc.get_data().mixer.lock().unwrap();
        assert_eq!(
            (m.voices[&plain].kind, m.voices[&hammer].kind, m.voices[&again].kind, m.voices[&dup].kind),
            (Kind::Effect, Kind::Hammer, Kind::Effect, Kind::Hammer)
        );
    }

    #[test]
    fn sound_buffers_lock_unlock_and_play_through_the_mixer() {
        let mut uc = com_uc();
        let ds = dsound(&mut uc);
        let fmt = wave_format(&mut uc, 2, 44100, 16);
        let buf = dsound_buffer(&mut uc, ds, 64, fmt);
        {
            let m = uc.get_data().mixer.lock().unwrap();
            let v = &m.voices[&buf];
            assert_eq!((v.channels, v.rate, v.bits, v.data.len()), (2, 44100, 16, 64));
        }
        // Lock the whole buffer (flag 2): wrap pointers are zero.
        let (p1, n1, p2, n2) = (scratch(&mut uc, 4), scratch(&mut uc, 4), scratch(&mut uc, 4), scratch(&mut uc, 4));
        assert_eq!(call(&mut uc, buf, "Lock", &[0, 0, p1, n1, p2, n2, 2]), 0);
        let (mem, n) = (rd32(&uc, p1), rd32(&uc, n1));
        assert_eq!(n, 64);
        assert_eq!((rd32(&uc, p2), rd32(&uc, n2)), (0, 0));
        wr_bytes(&mut uc, mem, &[1, 2, 3, 4]);
        assert_eq!(call(&mut uc, buf, "Unlock", &[mem, 4, 0, 0]), 0);
        assert_eq!(&uc.get_data().mixer.lock().unwrap().voices[&buf].data[..4], [1, 2, 3, 4]);
        // Wrapping lock: 16 bytes starting 8 before the end.
        assert_eq!(call(&mut uc, buf, "Lock", &[56, 16, p1, n1, p2, n2, 0]), 0);
        assert_eq!((rd32(&uc, n1), rd32(&uc, n2)), (8, 8));
        assert_eq!(rd32(&uc, p2), mem);
        // Playing, looping flag, status, position, volume/pan/frequency.
        assert_eq!(call(&mut uc, buf, "Play", &[0, 0, 1]), 0);
        let st = scratch(&mut uc, 4);
        call(&mut uc, buf, "GetStatus", &[st]);
        assert_eq!(rd32(&uc, st), 1 | 4);
        call(&mut uc, buf, "SetVolume", &[(-600i32) as u32]);
        call(&mut uc, buf, "SetPan", &[(-100i32) as u32]);
        call(&mut uc, buf, "SetFrequency", &[11025]);
        call(&mut uc, buf, "SetCurrentPosition", &[16]);
        {
            let m = uc.get_data().mixer.lock().unwrap();
            let v = &m.voices[&buf];
            assert_eq!((v.volume, v.pan, v.freq, v.pos), (-600, -100, Some(11025), 4.0));
        }
        call(&mut uc, buf, "SetFrequency", &[0]);
        assert_eq!(uc.get_data().mixer.lock().unwrap().voices[&buf].freq, None);
        let (cur, wr) = (scratch(&mut uc, 4), scratch(&mut uc, 4));
        call(&mut uc, buf, "GetCurrentPosition", &[cur, wr]);
        assert_eq!((rd32(&uc, cur), rd32(&uc, wr)), (16, 16));
        assert_eq!(call(&mut uc, buf, "Stop", &[]), 0);
        call(&mut uc, buf, "GetStatus", &[st]);
        assert_eq!(rd32(&uc, st), 0);
    }

    #[test]
    fn duplicate_buffers_copy_the_sound_but_not_the_playback_state() {
        let mut uc = com_uc();
        let ds = dsound(&mut uc);
        let fmt = wave_format(&mut uc, 1, 22050, 8);
        let buf = dsound_buffer(&mut uc, ds, 32, fmt);
        let (p1, n1) = (scratch(&mut uc, 4), scratch(&mut uc, 4));
        call(&mut uc, buf, "Lock", &[0, 32, p1, n1, 0, 0, 0]);
        let mem = rd32(&uc, p1);
        wr_bytes(&mut uc, mem, &[7; 32]);
        call(&mut uc, buf, "Play", &[0, 0, 0]);
        let out = scratch(&mut uc, 4);
        assert_eq!(call(&mut uc, ds, "DuplicateSoundBuffer", &[buf, out]), 0);
        let dup = rd32(&uc, out);
        assert_ne!(dup, buf);
        {
            let m = uc.get_data().mixer.lock().unwrap();
            assert_eq!(m.voices[&dup].data, vec![7; 32]);
            assert!(!m.voices[&dup].playing);
            assert!(m.voices[&buf].playing);
        }
        assert_eq!(call(&mut uc, ds, "DuplicateSoundBuffer", &[0xbad, out]), 0x8878_0032);
        // Releasing the last reference removes the voice from the mixer.
        assert_eq!(call(&mut uc, dup, "Release", &[]), 0);
        assert!(!uc.get_data().mixer.lock().unwrap().voices.contains_key(&dup));
        assert_eq!(call(&mut uc, ds, "SetCooperativeLevel", &[0, 2]), 0);
    }

    #[test]
    fn primary_buffer_has_no_voice_and_format_changes_only_touch_secondary_ones() {
        let mut uc = com_uc();
        let ds = dsound(&mut uc);
        let (d, out) = (scratch(&mut uc, 32), scratch(&mut uc, 4));
        wr32(&mut uc, d + 4, 1); // DSBCAPS_PRIMARYBUFFER
        assert_eq!(call(&mut uc, ds, "CreateSoundBuffer", &[d, out, 0]), 0);
        let prim = rd32(&uc, out);
        assert!(uc.get_data().mixer.lock().unwrap().voices.is_empty());
        let fmt = wave_format(&mut uc, 2, 44100, 16);
        assert_eq!(call(&mut uc, prim, "SetFormat", &[fmt]), 0);
        assert_eq!(call(&mut uc, prim, "Play", &[0, 0, 1]), 0);
        let sec = dsound_buffer(&mut uc, ds, 16, 0);
        let fmt = wave_format(&mut uc, 2, 11025, 12);
        call(&mut uc, sec, "SetFormat", &[fmt]);
        let m = uc.get_data().mixer.lock().unwrap();
        let v = &m.voices[&sec];
        assert_eq!((v.channels, v.rate, v.bits), (2, 11025, 8), "anything but 16 bits is treated as 8");
        drop(m);
        let caps = scratch(&mut uc, 96);
        wr32(&mut uc, caps, 96);
        assert_eq!(call(&mut uc, ds, "GetCaps", &[caps]), 0);
        assert_eq!((rd32(&uc, caps), rd32(&uc, caps + 8), rd32(&uc, caps + 12)), (96, 8000, 48000));
    }
}
