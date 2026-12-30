//! The barter state of the clans ([`crate::trade`]) and the per-clan slot lists. Roles are
//! inferred from the ports of P3-006 and *unverified* unless a field says otherwise.
//!
//! Each clan has two offers: what it gives (the "offer": counts of 26 unit types and 3 stock
//! kinds) and what it asks for (the "want"). A third pair of tables counts what was handed over.

use rl_mem::{Array, Global};

/// Unit types in the unit lists.
pub const UNIT_TYPES: u32 = 26;
/// Stock kinds in the stock lists (metal scraps, food, stone).
pub const STOCK_KINDS: u32 = 3;
/// The bytes of a clan's row in a unit list.
pub const UNIT_ROW: u32 = UNIT_TYPES * 2;
/// The bytes of a clan's row in a stock list.
pub const STOCK_ROW: u32 = STOCK_KINDS * 2;
/// The most distinct items an offer holds; `0x462870` allows adding to an offer below it.
pub const MAX_ITEMS: u8 = 6;

/// Per clan: which pair of lists its pick uses (0: offer lists, else the want lists); set by
/// `0x4622a9`.
pub const SIDE: Array<u8> = Array::new(0x496f88, 4);
/// Per clan: the clan it trades with, 0xff for none.
pub const PARTNER: Array<u8> = Array::new(0x496f8c, 4);
/// Per clan: when 1, [`crate::trade::partner_or_self`] answers the clan itself.
pub const SELF_ONLY: Array<u8> = Array::new(0x4e2928, 4);
/// Per clan: reset to 1 with the rest of the slot. Between two players of a network game: this one has agreed (C53).
pub const OPEN: Array<u8> = Array::new(0x4e292c, 4);
/// Per clan: a flag `0x461bea` flips and clears when a barter ends.
pub const SWAP_FLAG: Array<u8> = Array::new(0x4e2968, 4);
/// Per clan: the state of its barter (1 the messenger is there, 3 the screen is open, 4 agreed), reset to 0 with the slot.
pub const FLAG_4E2E7C: Array<u8> = Array::new(0x4e2e7c, 4);
/// Per clan: the ratio between the two sides' values in percent, set by `0x466bac`.
pub const RATIO: Array<u16> = Array::new(0x4e2930, 4);
/// Per clan: the clock of its barter, in counts of [`TIMES`]; reset to 0 with the slot.
pub const WORD_4E2938: Array<u16> = Array::new(0x4e2938, 4);
pub const WORD_4E2940: Array<u16> = Array::new(0x4e2940, 4);

/// Counts of units each clan offers: `[clan][unit type]` words.
pub const OFFER_UNITS: u32 = 0x4e29bc;
/// Counts of units each clan asks for.
pub const WANT_UNITS: u32 = 0x4e2a8c;
/// Counts of units already handed over (raised by `0x462c65` as the offer shrinks).
pub const GIVEN_UNITS: u32 = 0x4e2d2c;
/// Amounts of the stock kinds each clan offers: `[clan][kind]` words.
pub const OFFER_STOCK: u32 = 0x4e2cfc;
/// Amounts of the stock kinds each clan asks for.
pub const WANT_STOCK: u32 = 0x4e2d14;
/// Amounts of the stock kinds already handed over.
pub const GIVEN_STOCK: u32 = 0x4e2dfc;
/// The value of one unit of each type and of one of each stock kind.
pub const UNIT_PRICE: Array<u8> = Array::new(0x496fb0, UNIT_TYPES);
pub const STOCK_PRICE: Array<u8> = Array::new(0x496fcc, STOCK_KINDS);

/// The item the last pick took: what it was (1 unit, 2 stock) and its index, and the side.
pub const PICK_KIND: Global<u8> = Global::new(0x496f82);
pub const PICK_INDEX: Global<u8> = Global::new(0x496f83);
pub const PICK_SIDE: Global<u8> = Global::new(0x496f84);
/// The record `0x462c65` and `0x462d89` fill besides: two flags, the side, the kind, a counter
/// (a frame count that the item rows raise while the record shows its number, `0x463abb`) and the
/// index.
pub const PICK_FLAG_A: Global<u8> = Global::new(0x4e2910);
pub const PICK_FLAG_B: Global<u8> = Global::new(0x4e2911);
pub const PICK_SIDE_B: Global<u8> = Global::new(0x4e2912);
pub const PICK_KIND_B: Global<u8> = Global::new(0x4e2913);
pub const PICK_ZERO: Global<u8> = Global::new(0x4e2914);
pub const PICK_INDEX_B: Global<u8> = Global::new(0x4e2915);

/// The value of the want side minus the offer side, a word written by `0x466bac`
/// (`inventory/globals.csv`: `trade_value`).
pub const TRADE_VALUE: Global<u16> = Global::new(0x4e2948);

/// The empty value of a slot in [`SLOTS`].
pub const SLOT_EMPTY: u16 = 0xffff;
/// Word slots per clan.
pub const SLOT_COUNT: u32 = 10;
/// Per clan, ten words, 0xffff for an empty one (`0x461e33`, `0x4611e6`, `0x461e6e`).
pub const SLOTS: u32 = 0x4e296c;
/// The bytes of a clan's row in [`SLOTS`].
pub const SLOT_ROW: u32 = SLOT_COUNT * 2;

/// The first flagged unit type shown in the clan's own row of the trade screen (`0x46348e`).
/// Role *unverified*.
pub const FIRST_SHOWN_OWN: Global<u16> = Global::new(0x4e290e);
/// The same for the partner's row (`0x46361d`). Role *unverified*.
pub const FIRST_SHOWN_PARTNER: Global<u16> = Global::new(0x4e290c);
/// Non-zero while the pointer button is down, read by the trade screen click tests. Role
/// *unverified*.
pub const CLICK_FLAG: Global<u8> = Global::new(0x5099af);
/// Per clan, 26 flag bytes (the "given" flags, at `GIVEN_STOCK + 0x18`).
pub const GIVEN_FLAGS: u32 = 0x4e2e14;

/// Per clan, a word: which item panel the barter screen shows (1 the unit rows, 2 the stock row).
/// Role inferred from the draws of P3-031.
pub const PANEL_STATE: Array<u16> = Array::new(0x496fd0, 4);
/// The corner (x, y words) of the own unit panel frame and of the partner's, relative to the
/// rectangle ([`crate::layout::video::RECT_X`]).
pub const OWN_UNITS_X: u32 = 0x496e94;
pub const OWN_UNITS_Y: u32 = 0x496e98;
pub const PARTNER_UNITS_X: u32 = 0x496f3c;
pub const PARTNER_UNITS_Y: u32 = 0x496f40;
/// The same for the stock row frames.
pub const OWN_STOCK_X: u32 = 0x496eac;
pub const OWN_STOCK_Y: u32 = 0x496eb0;
pub const PARTNER_STOCK_X: u32 = 0x496f54;
pub const PARTNER_STOCK_Y: u32 = 0x496f58;
/// Unit types the AI may drop from its given set: nine words, then four (`0x460341`).
pub const AI_DROP_A: u32 = 0x496f94;
pub const AI_DROP_B: u32 = 0x496fa6;
/// Two lists of eight unit slots taken from a clan's slot buildings (`0x465fa1`, `0x4660bb`).
pub const TAKEN_UNITS_A: u32 = 0x4e2948;
pub const TAKEN_UNITS_B: u32 = 0x4e2958;
/// Ten records of 0x18 bytes of five dwords (hit slot index, x, y, width, height; only the low
/// words are used) that `0x464f44` registers as hit slots, shifted by the rectangle.
pub const PANEL_ZONES: u32 = 0x496e90;

/// A word compared with the tick counter's remainder by `0x466dd1` (the period of the trade
/// count-up). Role *unverified*.
pub const TIMES: Global<u16> = Global::new(0x496f90);
/// The panel zone words the barter screen reads (`0x465b8c`): the two words of the zone 8, a
/// position relative to the rectangle that the open/ratio marker is drawn at.
pub const MARKER_X: u32 = PANEL_ZONES + 0xdc;
pub const MARKER_Y: u32 = PANEL_ZONES + 0xe0;

/// The byte that the barter screen's click handler (`0x4670a8`) clears when the third zone slot
/// is clicked. Role *unverified*.
pub const CLICK_RESET_BYTE: Global<u8> = Global::new(0x496fd8);
/// The enabled byte of the four scroll arrows of the item rows (zones 3 to 6 of [`PANEL_ZONES`],
/// the arrows of the own row up and down, then of the partner's row); the byte after each is set
/// when the arrow is clicked.
pub const ARROW_OWN_UP: u32 = PANEL_ZONES + 0x44;
pub const ARROW_OWN_DOWN: u32 = PANEL_ZONES + 0x5c;
pub const ARROW_PARTNER_UP: u32 = PANEL_ZONES + 0x74;
pub const ARROW_PARTNER_DOWN: u32 = PANEL_ZONES + 0x8c;
