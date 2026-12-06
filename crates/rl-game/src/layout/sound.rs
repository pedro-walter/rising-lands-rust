//! The sound channels and their DirectSound buffers ([`crate::sound`]). Offsets come from the
//! ports in P3-011; roles are *unverified* unless a field says otherwise.

use rl_mem::{Global, view};

view! {
    /// A sound channel, 0x2c bytes. Records 0..19 are fixed channels; above them a stack of
    /// records whose top index is [`CHANNEL_TOP`] (at most 0x45).
    pub Channel @ 0x52137c, stride 0x2c, count 70 {
        /// Nonzero while the channel is in use.
        used: u8 @ 0x8,
        /// The channel volume (0x100 = full; forced to 0x100 when the sound's `+4` is 0x100).
        volume: u32 @ 0x10,
        /// 1 when the volume must be sent again ([`crate::sound::update_volumes`]).
        volume_dirty: u32 @ 0x14,
        /// The sound (its word at `+4` is tested).
        sound: u32 @ 0x18,
        /// A record whose byte at `+0xd` scales the volume (0 counts as 0x100).
        scale: u32 @ 0x1c,
        /// The buffer holder: `+0` the `IDirectSoundBuffer`, `+4` back to the channel.
        holder: u32 @ 0x20,
        /// Where the channel's index is kept (-1: stopped).
        index_ptr: u32 @ 0x28,
    }
}

/// The fixed channels [`crate::sound::update_volumes`] and [`crate::sound::move_to_free`]
/// look at.
pub const FIXED_CHANNELS: u32 = 20;
/// The index of the top channel record (0x13 when only the fixed ones exist).
pub const CHANNEL_TOP: Global<i32> = Global::new(0x498f68);
/// [`CHANNEL_TOP`] when no stacked record is left.
pub const CHANNEL_TOP_EMPTY: i32 = 0x13;
/// The highest [`CHANNEL_TOP`] [`crate::sound::push_channel`] gives out.
pub const CHANNEL_TOP_MAX: i32 = 0x46;

/// The music (or ambience) channel, a [`Channel`] of its own, and whether it plays.
pub const MUSIC_CHANNEL: Channel = Channel::from_addr(0x521f94);
pub const MUSIC_ON: Global<u32> = Global::new(0x521f90);
/// Set when some channel volume changed; cleared by [`crate::sound::update_volumes`].
pub const VOLUMES_DIRTY: Global<u32> = Global::new(0x521f88);
/// Set when the master volume changed: every channel is sent again.
pub const MASTER_DIRTY: Global<u32> = Global::new(0x498f5c);

/// The `SetVolume` values (hundredths of dB) indexed by `volume * scale * master >> 20`.
pub const VOLUME_DB: u32 = 0x498f14;
/// The master volume.
pub const MASTER_VOLUME: Global<u32> = Global::new(0x498f58);

/// Two stacks of (key, entry) pairs ([`crate::sound::pop_pair_a`]): base and top index (-1:
/// empty).
pub const PAIRS_A: u32 = 0x52211c;
pub const PAIRS_A_TOP: Global<i32> = Global::new(0x498f60);
pub const PAIRS_B: u32 = 0x52216c;
pub const PAIRS_B_TOP: Global<i32> = Global::new(0x498f64);

/// A counter [`crate::sound::pick_variant`] advances on every call.
pub const VARIANT_COUNTER: Global<u32> = Global::new(0x5221bc);

/// The `IDirectSound` object.
pub const DIRECT_SOUND: Global<u32> = Global::new(0x522228);
/// A dword cleared before `DirectSoundCreate` (`0x48bdf7`). Role *unverified*.
pub const DIRECT_SOUND_STATE: Global<u32> = Global::new(0x522224);
/// The `DirectSoundCreate` import thunk.
pub const DIRECT_SOUND_CREATE: u32 = 0x493a00;
/// `IDirectSound::SetCooperativeLevel`.
pub const SLOT_SET_COOPERATIVE_LEVEL: u32 = 0x18;
/// The dword after the channel records, set to 1 when a channel was started or restarted
/// (`0x48a218`). Role *unverified*.
pub const CHANNEL_STARTED: Global<u32> = Global::new(0x521f84);

/// IMA ADPCM tables: the index change per nibble (16 `i16`) and the step per index (89 `i16`).
/// The decoders read them as the high word of the dword two bytes before.
pub const ADPCM_INDEX: u32 = 0x498f6c;
pub const ADPCM_STEP: u32 = 0x498f8c;

/// The caption of the out-of-memory box of [`crate::sound::alloc_global`].
pub const ALLOC_CAPTION: u32 = 0x495530;
/// The game window, owner of message boxes.
pub const MAIN_WINDOW: Global<u32> = Global::new(0x4e27e8);
/// Global blocks held ([`crate::crt::io::free_global`] counts them off).
pub const GLOBAL_BLOCKS: Global<u32> = Global::new(0x522230);

/// `IDirectSound` / `IDirectSoundBuffer` method slots (byte offsets in the vtable).
pub const SLOT_RELEASE: u32 = 0x8;
pub const SLOT_CREATE_BUFFER: u32 = 0xc;
pub const SLOT_DUPLICATE: u32 = 0x14;
pub const SLOT_GET_STATUS: u32 = 0x24;
pub const SLOT_LOCK: u32 = 0x2c;
pub const SLOT_PLAY: u32 = 0x30;
pub const SLOT_SET_POSITION: u32 = 0x34;
pub const SLOT_SET_FORMAT: u32 = 0x38;
pub const SLOT_SET_VOLUME: u32 = 0x3c;
pub const SLOT_STOP: u32 = 0x48;
pub const SLOT_UNLOCK: u32 = 0x4c;

/// The scratch block (0x27100 bytes) `0x48c16c` allocates, where `0x48c141` reads sound data.
pub const SCRATCH_BLOCK: Global<u32> = Global::new(0x52222c);

/// Non-zero while a CD track plays (`0x467a4d` stops it).
pub const CD_PLAYING: Global<u8> = Global::new(0x4e2f28);
/// Non-zero while the CD audio device is open (`0x467b85` closes it).
pub const CD_OPEN: Global<u8> = Global::new(0x4e2f29);
/// A dword cleared when the track stops; `0x467a8c` stores in it the end time `0x4679d0`
/// answers (the clock in ms when the track will have played through).
pub const CD_TRACK: Global<u32> = Global::new(0x4e2f30);
/// The number of tracks of the disc, as the CD device reported it when opened (`0x467af6`).
pub const CD_TRACK_COUNT: Global<u32> = Global::new(0x4e2f2c);
/// The number of the CD track last started by `0x467a8c` (a dword), which `0x467bf0` starts
/// again when the track has played through and [`CD_REPEAT`] is set.
pub const CD_TRACK_NUMBER: Global<u32> = Global::new(0x496fdc);
/// The byte `0x467a8c` stores when a track starts (its second argument): non-zero makes
/// `0x467bf0` start the track again when it ends.
pub const CD_REPEAT: Global<u8> = Global::new(0x4e2f2a);
/// The MCI command pattern `play cdrud from %i` (takes the track number).
pub const MCI_PLAY: u32 = 0x4949ac;
/// The drive letter of the CD (a byte, sign-extended into the `open` command).
pub const CD_DRIVE: Global<u8> = Global::new(0x509594);
/// The MCI command strings `stop cdrud wait` and `close cdrud wait`.
pub const MCI_STOP: u32 = 0x49499c;
pub const MCI_CLOSE: u32 = 0x494a29;
/// The MCI commands of `0x4679d0`: set the time format to milliseconds, the length of a track
/// (a `printf` pattern taking the track number), set the time format back to `tmsf`.
pub const MCI_FORMAT_MS: u32 = 0x49493c;
pub const MCI_TRACK_LENGTH: u32 = 0x49495a;
pub const MCI_FORMAT_TMSF: u32 = 0x49497c;
/// The MCI commands of `0x467af6`: open the CD device (a `printf` pattern taking the drive
/// letter), ask for its number of tracks, set the time format to `tmsf`.
pub const MCI_OPEN: u32 = 0x4949bf;
pub const MCI_TRACK_COUNT: u32 = 0x4949e6;
pub const MCI_OPEN_FORMAT_TMSF: u32 = 0x494a09;

/// Set to 1 once [`crate::sound::init_sound`] has finished.
pub const SOUND_READY: Global<u8> = Global::new(0x521fc4);
/// The three sound bank records (state at +0) opened by [`crate::sound::init_sound`]; the music
/// bank holds the sounds 0x41, the second 0x42 and the third 0x50.
pub const BANK_A: u32 = 0x521fc8;
pub const BANK_B: u32 = 0x521fe4;
pub const BANK_C: u32 = 0x522000;
/// The text of the game's directory with a backslash, which the bank names are built on.
pub const SOUND_DIR: u32 = 0x52201c;
