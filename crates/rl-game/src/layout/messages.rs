//! The on-screen message queue: a ring of 256 records filled from the INI text file. Roles are
//! inferred from the ports in [`crate::messages`].

use rl_mem::{Global, view};

/// The index of the oldest message: the one being shown.
pub const MSG_READ: Global<u16> = Global::new(0x507d54);
/// The index the next message is stored at.
pub const MSG_WRITE: Global<u16> = Global::new(0x507d56);
/// Set when the ring is full (the write index caught up with the read index): pushes are dropped.
pub const MSG_FULL: Global<u8> = Global::new(0x507d58);
/// A byte cleared with the queue by `0x469908`. Role *unverified*.
pub const MSG_BYTE_59: Global<u8> = Global::new(0x507d59);

/// The offset of the text read from section `TEXTE` in a [`Message`] (250 bytes).
pub const TEXT_OFFSET: u32 = 0x4;
/// The offset of the text read from section `EVENEMENT` in a [`Message`] (250 bytes).
pub const EVENT_TEXT_OFFSET: u32 = 0x106;
/// The capacity of both texts, in bytes.
pub const TEXT_CAPACITY: u32 = 0xfa;
/// The delay a pushed message starts with.
pub const MSG_DELAY: u16 = 400;
/// The star marker of a text, and what [`Message::star_at`] holds when there is none.
pub const STAR: u8 = b'*';
pub const NO_STAR: u16 = 0xffff;

/// The guest strings `0x46994b` passes to `GetPrivateProfileStringA`: the empty default of the
/// event text, its section `EVENEMENT`, the empty default of the text, its section `TEXTE`, and
/// the buffer holding the INI file's path.
pub const INI_EVENT_DEFAULT: u32 = 0x494aec;
pub const INI_EVENT_SECTION: u32 = 0x494aed;
pub const INI_TEXT_DEFAULT: u32 = 0x494af7;
pub const INI_TEXT_SECTION: u32 = 0x494af8;
pub const INI_FILE: u32 = 0x509094;

view! {
    /// A queued message, 0x206 bytes. Roles inferred from `0x46994b`.
    pub Message @ 0x4e7754, stride 0x206, count 256 {
        /// The first byte pushed with the message.
        kind: u8 @ 0x0,
        /// The number pushed with the message; its decimal digits are the INI key.
        value: u16 @ 0x2,
        /// Where the `*` in the text was, plus one (it is cut there), or [`NO_STAR`].
        star_at: u16 @ 0x102,
        /// Counts down from [`MSG_DELAY`] while the message is shown.
        timer: u16 @ 0x104,
    }
}
