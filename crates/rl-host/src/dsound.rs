//! DirectSound on the host: the sound buffers and the calls the game makes on them, one trait
//! method per DirectSound method ([`DirectSound`]), and their implementation ([`Host`]) over the
//! mixer ([`crate::audio`]). The guest's COM stubs in `rl-hybrid` use the same [`Host`], so a port
//! and the original see the same answers.
//!
//! A buffer's samples are in guest memory ([`Mem`]); each secondary buffer also has a
//! [`Voice`], the mixer's private copy. What a method writes through a pointer argument (a new
//! object, a locked part, a status) is returned, and the caller writes it to guest memory.

use crate::audio::{Kind, Shared, Voice};
use crate::com::{Guest, Interface};
use crate::heap::Heap;
use crate::tape::Sounds;
use rl_mem::Mem;
use std::collections::HashMap;

/// `DS_OK`.
pub const DS_OK: u32 = 0;
/// `DSERR_INVALIDCALL`, the answer to a call on something that is not a buffer.
pub const NOT_A_BUFFER: u32 = 0x8878_0032;
/// `DSBCAPS_PRIMARYBUFFER`.
const CAPS_PRIMARY: u32 = 1;
/// `DSBPLAY_LOOPING`.
const PLAY_LOOPING: u32 = 1;
/// `DSBLOCK_ENTIREBUFFER`.
const LOCK_ENTIRE: u32 = 2;
/// `DSBSTATUS_PLAYING` and `DSBSTATUS_LOOPING`.
const STATUS_PLAYING: u32 = 1;
const STATUS_LOOPING: u32 = 4;

pub static DSOUND: Interface = Interface {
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

pub static DSBUFFER: Interface = Interface {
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

/// The fields of a `WAVEFORMATEX` the mixer uses.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Format {
    /// `nChannels` (+2).
    pub channels: u16,
    /// `nSamplesPerSec` (+4).
    pub rate: u32,
    /// `wBitsPerSample` (+0xe): anything but 16 is played as 8.
    pub bits: u16,
}

impl Format {
    /// Reads the first 16 bytes of a `WAVEFORMATEX`.
    pub fn parse(b: &[u8; 16]) -> Format {
        Format {
            channels: u16::from_le_bytes([b[2], b[3]]),
            rate: u32::from_le_bytes([b[4], b[5], b[6], b[7]]),
            bits: u16::from_le_bytes([b[14], b[15]]),
        }
    }

    fn apply(&self, v: &mut Voice) {
        v.channels = self.channels.max(1);
        v.rate = self.rate.max(1);
        v.bits = if self.bits == 16 { 16 } else { 8 };
    }
}

/// The fields of a `DSBUFFERDESC` that `CreateSoundBuffer` reads.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NewBuffer {
    /// `dwFlags` (+4).
    pub flags: u32,
    /// `dwBufferBytes` (+8); a primary buffer has none.
    pub bytes: u32,
    /// `lpwfxFormat` (+0x10): `None` for a null pointer.
    pub format: Option<Format>,
}

/// A locked part of a buffer: its guest address and its bytes.
pub type Part = (u32, u32);

/// The DirectSound calls a port makes, with the method's own arguments (what they point at already
/// read from guest memory) and its own result.
pub trait DirectSound {
    /// `DirectSoundCreate(NULL, &object, NULL)`: the result and the object.
    fn create(&mut self, heap: &mut Heap) -> (u32, u32);
    /// `IDirectSound::SetCooperativeLevel(window, level)`.
    fn set_cooperative_level(&mut self, ds: u32, window: u32, level: u32) -> u32;
    /// `IDirectSound::CreateSoundBuffer(&desc, &buffer, NULL)`: the result and the buffer.
    fn create_sound_buffer(&mut self, heap: &mut Heap, ds: u32, desc: &NewBuffer) -> (u32, u32);
    /// `IDirectSound::DuplicateSoundBuffer(source, &buffer)`: the result and the buffer, which is
    /// written only when the result is [`DS_OK`].
    fn duplicate_sound_buffer(&mut self, heap: &mut Heap, ds: u32, source: u32) -> (u32, u32);
    /// `IDirectSoundBuffer::SetFormat(&format)`; a primary buffer ignores it.
    fn set_format(&mut self, buffer: u32, format: &Format) -> u32;
    /// `IDirectSoundBuffer::Lock(offset, bytes, &p1, &n1, &p2, &n2, flags)`: the result and, when
    /// it succeeds, the locked part and what wraps to the buffer's start (address 0: nothing).
    fn lock(&mut self, buffer: u32, offset: u32, bytes: u32, flags: u32) -> (u32, Option<[Part; 2]>);
    /// `IDirectSoundBuffer::Unlock(p1, n1, p2, n2)`.
    fn unlock(&mut self, buffer: u32, parts: [Part; 2]) -> u32;
    /// `IDirectSoundBuffer::Play(0, 0, flags)`.
    fn play(&mut self, buffer: u32, flags: u32) -> u32;
    /// `IDirectSoundBuffer::Stop()`.
    fn stop(&mut self, buffer: u32) -> u32;
    /// `IDirectSoundBuffer::SetCurrentPosition(position)`, in bytes.
    fn set_current_position(&mut self, buffer: u32, position: u32) -> u32;
    /// `IDirectSoundBuffer::SetVolume(volume)`, in hundredths of a dB.
    fn set_volume(&mut self, buffer: u32, volume: u32) -> u32;
    /// `IDirectSoundBuffer::GetStatus(&status)`: the result and the status.
    fn get_status(&mut self, buffer: u32) -> (u32, u32);
    /// `Release()` of any DirectSound object: the references left.
    fn release(&mut self, heap: &mut Heap, object: u32) -> u32;
    /// Not a DirectSound call: the game is about to load a sound of bank `bank` (the bank's guest
    /// address) into a new buffer, for the request whose key is the guest dword at `request`. The
    /// volume options (`docs/FIXES.md` F16) sort the buffers by it ([`Kind::of_sound`]).
    fn loading(&mut self, bank: u32, request: u32);
}

/// A sound buffer of the game.
#[derive(Clone, Copy, Debug)]
pub struct Buffer {
    /// The guest address of the samples, which duplicates share.
    pub mem: u32,
    pub size: u32,
    pub primary: bool,
}

/// The sound buffers by guest address.
#[derive(Default)]
pub struct Objects {
    pub buffers: HashMap<u32, Buffer>,
    /// The kind of the sound about to be loaded: the next secondary buffer takes it.
    pub next_kind: Kind,
}

/// [`DirectSound`] on the host, over guest memory and the mixer.
pub struct Host<'a, M: Mem> {
    pub objects: &'a mut Objects,
    pub mixer: &'a Shared,
    pub guest: Guest<'a, M>,
    /// A player's game is recorded or played back.
    pub tape: Option<&'a mut Sounds>,
}

impl<M: Mem> Host<'_, M> {
    /// Runs `f` on `buffer`'s voice, if it has one.
    fn voice(&mut self, buffer: u32, f: impl FnOnce(&mut Voice)) {
        if let Some(v) = self.mixer.lock().unwrap().voices.get_mut(&buffer) {
            f(v);
        }
    }

    /// Copies a secondary buffer's guest memory into the mixer's copy. The game fills its buffers
    /// by writing straight into the memory it got from `Lock` (also after `Unlock`), so `Unlock`
    /// alone sees only part of the sound and speech was cut short.
    fn sync(&mut self, buffer: u32) {
        let Some(&Buffer { mem, primary: false, .. }) = self.objects.buffers.get(&buffer) else { return };
        if let Some(v) = self.mixer.lock().unwrap().voices.get_mut(&buffer) {
            self.guest.get().mem.rd_bytes(mem, &mut v.data);
        }
    }

    /// `IDirectSoundBuffer::SetPan(pan)`, in hundredths of a dB.
    pub fn set_pan(&mut self, buffer: u32, pan: u32) -> u32 {
        self.voice(buffer, |v| v.pan = pan as i32);
        DS_OK
    }

    /// `IDirectSoundBuffer::SetFrequency(hertz)`; 0 is the format's own.
    pub fn set_frequency(&mut self, buffer: u32, hertz: u32) -> u32 {
        self.voice(buffer, |v| v.freq = (hertz != 0).then_some(hertz));
        DS_OK
    }

    /// `IDirectSoundBuffer::GetCurrentPosition(&play, &write)`: the result and the play position
    /// in bytes (the write position is the same).
    pub fn current_position(&mut self, buffer: u32) -> (u32, u32) {
        self.sync(buffer);
        let mut pos = 0;
        self.voice(buffer, |v| pos = v.pos as u32 * (v.channels as u32 * v.bits as u32 / 8));
        (DS_OK, pos)
    }
}

impl<M: Mem> DirectSound for Host<'_, M> {
    fn create(&mut self, heap: &mut Heap) -> (u32, u32) {
        (DS_OK, self.guest.new_object(heap, &DSOUND))
    }

    fn set_cooperative_level(&mut self, _ds: u32, _window: u32, _level: u32) -> u32 {
        DS_OK
    }

    fn create_sound_buffer(&mut self, heap: &mut Heap, _ds: u32, desc: &NewBuffer) -> (u32, u32) {
        let primary = desc.flags & CAPS_PRIMARY != 0;
        let size = if primary { 0 } else { desc.bytes };
        let mem = heap.alloc(size.max(16));
        let zeros = vec![0; heap.size(mem).expect("just allocated") as usize];
        self.guest.get().mem.wr_bytes(mem, &zeros);
        let b = self.guest.new_object(heap, &DSBUFFER);
        self.objects.buffers.insert(b, Buffer { mem, size, primary });
        if !primary {
            let mut v = Voice::new(size as usize);
            v.kind = std::mem::take(&mut self.objects.next_kind);
            if let Some(f) = desc.format {
                f.apply(&mut v);
            }
            self.mixer.lock().unwrap().voices.insert(b, v);
        }
        (DS_OK, b)
    }

    fn duplicate_sound_buffer(&mut self, heap: &mut Heap, _ds: u32, source: u32) -> (u32, u32) {
        let Some(&buffer) = self.objects.buffers.get(&source) else { return (NOT_A_BUFFER, 0) };
        let b = self.guest.new_object(heap, &DSBUFFER);
        self.objects.buffers.insert(b, buffer);
        self.sync(source);
        let mut mixer = self.mixer.lock().unwrap();
        if let Some(mut v) = mixer.voices.get(&source).cloned() {
            v.playing = false;
            v.pos = 0.0;
            mixer.voices.insert(b, v);
        }
        (DS_OK, b)
    }

    fn set_format(&mut self, buffer: u32, format: &Format) -> u32 {
        self.voice(buffer, |v| format.apply(v));
        DS_OK
    }

    fn lock(&mut self, buffer: u32, offset: u32, bytes: u32, flags: u32) -> (u32, Option<[Part; 2]>) {
        let Some(&Buffer { mem, size, .. }) = self.objects.buffers.get(&buffer) else { return (NOT_A_BUFFER, None) };
        let offset = offset.min(size);
        let bytes = if flags & LOCK_ENTIRE != 0 { size } else { bytes };
        let first = bytes.min(size - offset);
        let rest = bytes - first;
        (DS_OK, Some([(mem + offset, first), (if rest > 0 { mem } else { 0 }, rest.min(size))]))
    }

    /// Copies what the guest wrote into the mixer's copy.
    fn unlock(&mut self, buffer: u32, parts: [Part; 2]) -> u32 {
        let Some(&Buffer { mem, .. }) = self.objects.buffers.get(&buffer) else { return DS_OK };
        let mut mixer = self.mixer.lock().unwrap();
        let Some(v) = mixer.voices.get_mut(&buffer) else { return DS_OK };
        for (p, n) in parts {
            let off = p.wrapping_sub(mem) as usize;
            if p != 0 && off < v.data.len() {
                let end = off.saturating_add(n as usize).min(v.data.len());
                self.guest.get().mem.rd_bytes(p, &mut v.data[off..end]);
            }
        }
        DS_OK
    }

    fn play(&mut self, buffer: u32, flags: u32) -> u32 {
        self.sync(buffer);
        self.voice(buffer, |v| {
            v.playing = true;
            v.looping = flags & PLAY_LOOPING != 0;
        });
        if let Some(t) = self.tape.as_deref_mut() {
            t.set(buffer, STATUS_PLAYING | if flags & PLAY_LOOPING != 0 { STATUS_LOOPING } else { 0 });
        }
        DS_OK
    }

    fn stop(&mut self, buffer: u32) -> u32 {
        self.voice(buffer, |v| v.playing = false);
        if let Some(t) = self.tape.as_deref_mut() {
            t.set(buffer, 0);
        }
        DS_OK
    }

    fn set_current_position(&mut self, buffer: u32, position: u32) -> u32 {
        self.voice(buffer, |v| {
            v.pos = (position as usize / (v.channels as usize * v.bits as usize / 8).max(1)) as f64;
        });
        DS_OK
    }

    fn set_volume(&mut self, buffer: u32, volume: u32) -> u32 {
        self.voice(buffer, |v| v.volume = volume as i32);
        DS_OK
    }

    fn get_status(&mut self, buffer: u32) -> (u32, u32) {
        self.sync(buffer);
        let mut status = 0;
        self.voice(buffer, |v| {
            if v.playing {
                status = STATUS_PLAYING | if v.looping { STATUS_LOOPING } else { 0 };
            }
        });
        if let Some(t) = self.tape.as_deref_mut() {
            status = t.status(buffer, status);
        }
        (DS_OK, status)
    }

    fn release(&mut self, heap: &mut Heap, object: u32) -> u32 {
        let n = self.guest.get().table.release(object);
        if n == 0
            && let Some(b) = self.objects.buffers.remove(&object)
        {
            // The buffer no longer plays, and its samples' memory is given back with the last
            // of the duplicates that share it.
            self.mixer.lock().unwrap().voices.remove(&object);
            if let Some(t) = self.tape.as_deref_mut() {
                t.forget(object);
            }
            if !self.objects.buffers.values().any(|o| o.mem == b.mem) {
                heap.free(b.mem);
            }
        }
        n
    }

    fn loading(&mut self, bank: u32, request: u32) {
        self.objects.next_kind = Kind::of_sound(bank, self.guest.get().mem.rd32(request));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::com::Table;
    use rl_mem::Flat;

    struct Rig {
        objects: Objects,
        com: Table,
        mixer: Shared,
        mem: Flat,
        heap: Heap,
    }

    const PCM: Format = Format { channels: 1, rate: 44100, bits: 16 };

    impl Rig {
        fn new() -> Rig {
            Rig {
                objects: Objects::default(),
                com: Table::default(),
                mixer: Shared::default(),
                mem: Flat::new(),
                heap: Heap::default(),
            }
        }

        fn run<R>(&mut self, f: impl FnOnce(&mut Host<'_, &mut Flat>, &mut Heap) -> R) -> R {
            let guest = Guest::new(&mut self.com, &mut self.mem);
            let mut h = Host { objects: &mut self.objects, mixer: &self.mixer, guest, tape: None };
            f(&mut h, &mut self.heap)
        }

        fn buffer(&mut self, bytes: u32) -> u32 {
            let d = NewBuffer { flags: 0xe0, bytes, format: Some(PCM) };
            let (r, b) = self.run(|h, heap| h.create_sound_buffer(heap, 0, &d));
            assert_eq!(r, DS_OK);
            b
        }

        /// Runs `f` on a buffer's voice.
        fn voice<R>(&self, b: u32, f: impl FnOnce(&Voice) -> R) -> R {
            f(&self.mixer.lock().unwrap().voices[&b])
        }

        fn mix(&self, samples: usize) -> Vec<i16> {
            let mut out = vec![0; samples];
            self.mixer.lock().unwrap().mix(&mut out);
            out
        }
    }

    #[test]
    fn slots_follow_the_interfaces() {
        assert_eq!((DSOUND.slot("DuplicateSoundBuffer"), DSOUND.slot("SetCooperativeLevel")), (Some(0x14), Some(0x18)));
        assert_eq!((DSBUFFER.slot("Lock"), DSBUFFER.slot("Unlock")), (Some(0x2c), Some(0x4c)));
    }

    #[test]
    fn a_format_comes_from_a_waveformatex() {
        let b = [1, 0, 2, 0, 0x44, 0xac, 0, 0, 9, 9, 9, 9, 4, 0, 16, 0];
        assert_eq!(Format::parse(&b), Format { channels: 2, rate: 44100, bits: 16 });
        let mut v = Voice::new(0);
        Format { channels: 0, rate: 0, bits: 12 }.apply(&mut v);
        assert_eq!((v.channels, v.rate, v.bits), (1, 1, 8));
    }

    #[test]
    fn a_buffer_is_filled_played_and_stopped() {
        let mut r = Rig::new();
        let (ok, ds) = r.run(|h, heap| h.create(heap));
        assert_eq!((ok, r.run(|h, _| h.set_cooperative_level(ds, 1, 2))), (DS_OK, DS_OK));
        let b = r.buffer(8);
        let (ok, parts) = r.run(|h, _| h.lock(b, 0, 8, 0));
        let [(p, n), wrapped] = parts.unwrap();
        assert_eq!((ok, n, wrapped), (DS_OK, 8, (0, 0)));
        r.mem.wr_bytes(p, &[0, 64, 0, 64, 0, 64, 0, 64]);
        assert_eq!(r.run(|h, _| h.unlock(b, [(p, 4), (0, 0)])), DS_OK);
        r.voice(b, |v| assert_eq!(v.data, [0, 64, 0, 64, 0, 0, 0, 0], "only what was unlocked"));
        assert_eq!(r.run(|h, _| h.get_status(b)), (DS_OK, 0));
        assert_eq!(r.run(|h, _| h.play(b, 0)), DS_OK);
        r.voice(b, |v| assert_eq!(v.data[4..], [0, 64, 0, 64], "playing takes in the rest"));
        assert_eq!(r.run(|h, _| h.get_status(b)), (DS_OK, 1));
        assert_eq!(r.mix(4), [16383; 4]);
        assert_eq!(r.run(|h, _| h.current_position(b)), (DS_OK, 4));
        assert_eq!(r.run(|h, _| h.stop(b)), DS_OK);
        assert_eq!((r.mix(2), r.run(|h, _| h.get_status(b))), (vec![0; 2], (DS_OK, 0)));
        r.run(|h, _| {
            assert_eq!((h.set_current_position(b, 2), h.play(b, 1)), (DS_OK, DS_OK));
            assert_eq!(h.get_status(b), (DS_OK, 5), "looping");
            assert_eq!((h.set_volume(b, -600i32 as u32), h.set_pan(b, 50), h.set_frequency(b, 9)), (0, 0, 0));
        });
        r.voice(b, |v| assert_eq!((v.pos, v.volume, v.pan, v.freq), (1.0, -600, 50, Some(9))));
        r.run(|h, _| h.set_frequency(b, 0));
        r.voice(b, |v| assert_eq!(v.freq, None));
        r.run(|h, _| h.set_format(b, &Format { channels: 2, ..PCM }));
        r.voice(b, |v| assert_eq!(v.channels, 2));
    }

    #[test]
    fn locks_wrap_and_fail_off_a_buffer() {
        let mut r = Rig::new();
        let b = r.buffer(64);
        let mem = r.objects.buffers[&b].mem;
        r.run(|h, _| {
            assert_eq!(h.lock(b, 56, 16, 0), (DS_OK, Some([(mem + 56, 8), (mem, 8)])));
            assert_eq!(h.lock(b, 8, 1, 2), (DS_OK, Some([(mem + 8, 56), (mem, 8)])), "the whole buffer");
            assert_eq!(h.lock(b, 100, 4, 0), (DS_OK, Some([(mem + 64, 0), (mem, 4)])), "past the end");
            assert_eq!(h.lock(1, 0, 4, 0), (NOT_A_BUFFER, None));
            assert_eq!(h.unlock(1, [(mem, 4), (0, 0)]), DS_OK);
            assert_eq!(h.unlock(b, [(mem - 4, 8), (mem + 60, 100)]), DS_OK, "outside the buffer");
        });
    }

    #[test]
    fn a_primary_buffer_has_no_voice() {
        let mut r = Rig::new();
        let (_, b) = r.run(|h, heap| h.create_sound_buffer(heap, 0, &NewBuffer { flags: 1, bytes: 64, format: None }));
        assert!(r.mixer.lock().unwrap().voices.is_empty());
        r.run(|h, heap| {
            assert_eq!((h.set_format(b, &PCM), h.play(b, 1), h.get_status(b)), (DS_OK, DS_OK, (DS_OK, 0)));
            assert_eq!(h.release(heap, b), 0);
        });
        assert!(r.objects.buffers.is_empty());
    }

    #[test]
    fn duplicates_share_the_samples_until_the_last_release() {
        let mut r = Rig::new();
        let b = r.buffer(32);
        let mem = r.objects.buffers[&b].mem;
        r.mem.wr_bytes(mem, &[7; 32]);
        r.run(|h, _| h.play(b, 0));
        r.mix(4);
        let (ok, dup) = r.run(|h, heap| h.duplicate_sound_buffer(heap, 0, b));
        assert!(ok == DS_OK && dup != b);
        r.voice(dup, |v| assert_eq!((v.data.as_slice(), v.playing, v.pos), (&[7; 32][..], false, 0.0)));
        r.run(|h, heap| {
            assert_eq!(h.duplicate_sound_buffer(heap, 0, 0xbad), (NOT_A_BUFFER, 0));
            h.guest.get().table.add_ref(b);
            assert_eq!(h.release(heap, b), 1);
            assert_eq!(h.release(heap, b), 0);
            assert!(heap.size(mem).is_some(), "the duplicate still uses it");
        });
        assert!(!r.mixer.lock().unwrap().voices.contains_key(&b));
        r.run(|h, heap| {
            assert_eq!(h.release(heap, dup), 0);
            assert!(heap.size(mem).is_none());
            assert_eq!(h.release(heap, dup), 0, "again: nothing to free");
        });
    }

    #[test]
    fn a_new_buffer_takes_the_kind_of_the_sound_being_loaded() {
        let mut r = Rig::new();
        let request = r.heap.alloc(16);
        r.mem.wr32(request, 0x0007_2501);
        r.run(|h, _| h.loading(0x522000, request));
        let (hammer, plain) = (r.buffer(16), r.buffer(16));
        r.voice(hammer, |v| assert_eq!(v.kind, Kind::Hammer));
        r.voice(plain, |v| assert_eq!(v.kind, Kind::Effect, "one buffer only"));
        r.run(|h, _| h.loading(0x522000, 0));
        let speech = r.buffer(16);
        r.voice(speech, |v| assert_eq!(v.kind, Kind::Speech));
    }
}
