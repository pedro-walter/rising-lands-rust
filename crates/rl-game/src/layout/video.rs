//! The DirectDraw objects and the screen-shake state of the game view. Roles are inferred from
//! the ports in [`crate::video`]; the COM method slots follow the `IDirectDrawSurface` vtable.

use rl_mem::{Array, Global};

/// The DirectDraw object; released last by `0x43f68c`.
pub const DD_OBJECT: Global<u32> = Global::new(0x4e1788);
/// The primary surface (`IDirectDrawSurface`; the target of the blits of `0x43f14f`).
pub const PRIMARY_SURFACE: Global<u32> = Global::new(0x4e178c);
/// The surface blitted from (the back buffer; role inferred).
pub const BACK_SURFACE: Global<u32> = Global::new(0x4e1790);
/// A third COM object released by `0x43f68c` (palette or clipper, *unverified*).
pub const DD_EXTRA: Global<u32> = Global::new(0x4e1794);
/// A COM object released by `0x43f68c` before everything else (*unverified*).
pub const DD_FIRST: Global<u32> = Global::new(0x4e179c);
/// Non-zero while the back surface is locked (cleared by `0x43f445` after a successful unlock).
pub const BACK_LOCKED: Global<u32> = Global::new(0x4e17a4);
/// Lock countdown of the back surface: `0x43f445` unlocks when it reaches 0.
pub const BACK_LOCK_COUNT: Global<i32> = Global::new(0x4e17a8);
/// A byte stored by `0x43f92a` (role *unverified*).
pub const VIDEO_BYTE: Global<u8> = Global::new(0x4e17b8);
/// A word stored by `0x43f92a` (role *unverified*).
pub const VIDEO_WORD: Global<u16> = Global::new(0x4963c0);

/// The strength of the screen shake: the vertical offset is a table entry modulo this; it counts
/// down by one every second tick.
pub const SHAKE_AMOUNT: Global<u8> = Global::new(0x4dfb44);
/// The shake offsets, indexed by [`SHAKE_INDEX`].
pub const SHAKE_TABLE: Array<u8> = Array::new(0x4e1c18, 0x100);
/// The next entry of [`SHAKE_TABLE`] (wraps at 256).
pub const SHAKE_INDEX: Global<u8> = Global::new(0x4e1d18);
/// The dword whose top byte (0x508f90, signed) is shifted left by 5 to a blit offset.
pub const VIEW_OFFSET_DWORD: u32 = 0x508f8d;

/// The map position (`y << 8 | x`) that `0x440b63` centres the view on, or 0xffff for none.
pub const FOCUS_TILE: Global<u16> = Global::new(0x496acc);
/// A tick count; the focus of `0x440b63` is used for 1000 ticks after it.
pub const FOCUS_TICK: Global<u32> = Global::new(0x4e19c0);

/// Frames drawn since the last frame-rate update (`0x43f710`).
pub const FRAME_COUNT: Global<u16> = Global::new(0x4e17ae);
/// The tick count of the last frame-rate update.
pub const FPS_TICK: Global<u32> = Global::new(0x4e17b0);
/// The tick count read by the last `0x43f710`.
pub const LAST_TICK: Global<u32> = Global::new(0x4e17b4);
/// The frame rate as two ASCII digits and a terminating zero.
pub const FPS_TEXT: u32 = 0x496394;
/// A byte `0x43f710` writes in decimal to [`NUMBER_TEXT`] (role *unverified*).
pub const NUMBER_VALUE: Global<u8> = Global::new(0x49a05b);
/// The text buffer of [`NUMBER_VALUE`].
pub const NUMBER_TEXT: u32 = 0x4963b4;

/// The `DirectDrawCreate` import thunk.
pub const DIRECT_DRAW_CREATE: u32 = 0x493a30;
/// `IDirectDraw::CreateSurface`.
pub const SLOT_CREATE_SURFACE: u32 = 0x18;
/// `IDirectDraw::SetCooperativeLevel`.
pub const SLOT_SET_COOPERATIVE_LEVEL: u32 = 0x50;
/// `IDirectDraw::SetDisplayMode`.
pub const SLOT_SET_DISPLAY_MODE: u32 = 0x54;
/// `IDirectDrawSurface::Lock`.
pub const SLOT_LOCK: u32 = 0x64;
/// Bytes of a `DDSURFACEDESC`.
pub const SURFACE_DESC_BYTES: u32 = 0x6c;

/// `IDirectDrawSurface::BltFast`.
pub const SLOT_BLT_FAST: u32 = 0x1c;
/// `IDirectDrawSurface::IsLost`.
pub const SLOT_IS_LOST: u32 = 0x60;
/// `IDirectDrawSurface::Restore`.
pub const SLOT_RESTORE: u32 = 0x6c;
/// `IDirectDrawSurface::Unlock`.
pub const SLOT_UNLOCK: u32 = 0x80;
/// `IUnknown::Release`.
pub const SLOT_RELEASE: u32 = 0x8;
/// `DDERR_SURFACELOST`.
pub const DDERR_SURFACELOST: u32 = 0x8876_01c2;
/// `DDERR_WASSTILLDRAWING`.
pub const DDERR_WASSTILLDRAWING: u32 = 0x8876_021c;

/// A rectangle in pixels that `0x461efc` keeps inside the view: position (x, y) and size
/// (width, height); `0x4620dc` and `0x4620f2` read them out. Role *unverified* (a selection
/// box or a cursor image).
pub const RECT_X: Global<u16> = Global::new(0x4e2906);
pub const RECT_Y: Global<u16> = Global::new(0x496f80);
pub const RECT_W: Global<u16> = Global::new(0x496f7c);
pub const RECT_H: Global<u16> = Global::new(0x496f7e);
/// The position of the rectangle relative to a point (`0x4620bb`).
pub const RECT_DX: Global<u16> = Global::new(0x4e2908);
pub const RECT_DY: Global<u16> = Global::new(0x4e290a);
/// The byte (signed, at the top of [`VIEW_OFFSET_DWORD`]) whose multiple of 32 bounds the
/// rectangle.
pub const VIEW_OFFSET_BYTE: Global<u8> = Global::new(0x508f90);

/// A locked block freed by the shutdown `0x40f589` (role *unverified*).
pub const BLOCK_A: Global<u32> = Global::new(0x49a038);
/// A second locked block freed by the shutdown `0x40f589`: the screen bytes under the text box
/// of `0x45a218` are saved to it.
pub const BLOCK_B: Global<u32> = Global::new(0x49a03c);
