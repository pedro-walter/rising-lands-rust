//! The game view's DirectDraw surfaces (blits, locks, release) and the view centring.
//!
//! COM calls go through the object's vtable in guest memory and `Ctx::call`, as the original does.

use crate::layout::TICK_COUNTER;
use crate::layout::map::{MAP_HEIGHT, MAP_WIDTH, VIEW_H, VIEW_LIMIT_0, VIEW_W};
use crate::layout::video::*;
use crate::port::{Ctx, Mem, Regs, port};

/// Calls method `slot` of the COM object `obj` with `args` after the object pointer.
pub(crate) fn com(ctx: &mut Ctx, obj: u32, slot: u32, args: &[u32]) -> u32 {
    let vtable = ctx.rd32(obj);
    let method = ctx.rd32(vtable.wrapping_add(slot));
    let mut stack = Vec::with_capacity(args.len() + 1);
    stack.push(obj);
    stack.extend_from_slice(args);
    ctx.call(method, Regs::default(), &stack).eax
}

/// `IsLost`, then `Restore` when the surface was lost (the result of `Restore` is ignored).
fn restore_if_lost(ctx: &mut Ctx, surface: u32) {
    if com(ctx, surface, SLOT_IS_LOST, &[]) == DDERR_SURFACELOST {
        com(ctx, surface, SLOT_RESTORE, &[]);
    }
}

/// The blit offset: the signed top byte of the dword at [`VIEW_OFFSET_DWORD`], times 32.
fn view_offset(ctx: &Ctx) -> u32 {
    (((ctx.rd32(VIEW_OFFSET_DWORD) as i32) >> 24) as u32) << 5
}

/// Blits `rect` of the back surface to the primary surface at `(x, y)`: again while DirectDraw
/// says it is still drawing, after a `Restore` when the surface is lost (which does not retry).
fn blit_primary(ctx: &mut Ctx, x: impl Fn(&Ctx) -> u32, y: impl Fn(&Ctx) -> u32, rect: u32) {
    loop {
        let dst = PRIMARY_SURFACE.get(ctx);
        let src = BACK_SURFACE.get(ctx);
        let (x, y) = (x(ctx), y(ctx));
        let r = com(ctx, dst, SLOT_BLT_FAST, &[x, y, src, rect, 0x10]);
        if r == 0 {
            return;
        }
        if r == DDERR_SURFACELOST {
            let p = PRIMARY_SURFACE.get(ctx);
            if com(ctx, p, SLOT_RESTORE, &[]) != 0 {
                return;
            }
        } else if r == DDERR_WASSTILLDRAWING {
            continue;
        }
        return;
    }
}

/// Guest `0x43f14f`: copies the back surface to the primary one with the screen shake: a first
/// pass of the view (shifted down by a shake offset taken from [`SHAKE_TABLE`], which also ages
/// [`SHAKE_AMOUNT`] every second tick), and when `second` is not 0 a second pass of the strip
/// below the view. The rectangles depend on the view limit (0x320 is the large mode).
#[port(0x43f14f, abi = "eax=second:u8", check = 0x4ab0_a2b6, clobbers = "eax, eflags")]
pub fn present(ctx: &mut Ctx, second: u8) {
    let amount = SHAKE_AMOUNT.get(ctx) as u32;
    let mut shake = 0u32;
    if amount != 0 {
        let idx = SHAKE_INDEX.get(ctx);
        shake = SHAKE_TABLE.get(ctx, idx as u32) as u32 % amount;
        SHAKE_INDEX.set(ctx, idx.wrapping_add(1));
        if TICK_COUNTER.get(ctx) & 1 == 0 {
            SHAKE_AMOUNT.set(ctx, (amount as u8).wrapping_sub(1));
        }
    }
    let large = VIEW_LIMIT_0.get(ctx) as u32 == 0x320;
    let view_w = (VIEW_W.get(ctx) as u32) << 5;
    let view_h = (VIEW_H.get(ctx) as u32) << 5;
    let rect = if large {
        let v = view_offset(ctx);
        [v, v.wrapping_add(shake), view_w.wrapping_sub(v), view_h.wrapping_sub(v)]
    } else {
        [0, shake, view_w, view_h]
    };
    ctx.with_stack(0x20, |ctx, base| {
        for (i, v) in rect.iter().enumerate() {
            ctx.wr32(base + 4 * i as u32, *v);
        }
        blit_primary(ctx, view_offset, view_offset, base);
        if second != 0 {
            let rect = if large { [0, 0x220, 0x320, 0x258] } else { [0, 0x220, 0x280, 0x258] };
            for (i, v) in rect.iter().enumerate() {
                ctx.wr32(base + 4 * i as u32, *v);
            }
            blit_primary(ctx, |_| 0, |ctx| (VIEW_H.get(ctx) as u32) << 5, base);
        }
    });
}

/// Guest `0x43f381`: restores the primary surface if it was lost, then calls its `Unlock` with
/// `arg`. EAX is the `Unlock` result with AL set to whether that was 0.
#[port(0x43f381, abi = "eax=arg:u32 -> eax", check = 0xfa70_b2ee, clobbers = "eflags")]
pub fn unlock_primary(ctx: &mut Ctx, arg: u32) -> u32 {
    let s = PRIMARY_SURFACE.get(ctx);
    restore_if_lost(ctx, s);
    let r = com(ctx, s, SLOT_UNLOCK, &[arg]);
    (r & !0xff) | (r == 0) as u32
}

/// Guest `0x43f445`: counts [`BACK_LOCK_COUNT`] down while the back surface is locked
/// ([`BACK_LOCKED`]) and, when it reaches 0, restores the surface if lost and unlocks it with
/// `arg`; a failed unlock keeps the lock. AL is 1 on success and 0 when nothing is locked or the
/// unlock fails; the rest of EAX is `arg`, or the unlock result when that was called.
#[port(0x43f445, abi = "eax=arg:u32 -> eax", check = 0xf270_a656, clobbers = "eflags")]
pub fn unlock_back(ctx: &mut Ctx, arg: u32) -> u32 {
    let count = BACK_LOCK_COUNT.get(ctx);
    if count <= 0 || BACK_LOCKED.get(ctx) == 0 {
        return arg & !0xff;
    }
    let left = count.wrapping_sub(1);
    BACK_LOCK_COUNT.set(ctx, left);
    if left > 0 {
        return (arg & !0xff) | 1;
    }
    let s = BACK_SURFACE.get(ctx);
    restore_if_lost(ctx, s);
    let r = com(ctx, s, SLOT_UNLOCK, &[arg]);
    if r != 0 {
        return r & !0xff;
    }
    BACK_LOCKED.set(ctx, 0);
    1
}

/// Releases `obj` (if set) and clears its global.
fn release_global(ctx: &mut Ctx, g: rl_mem::Global<u32>) {
    let obj = g.get(ctx);
    if obj != 0 {
        com(ctx, obj, SLOT_RELEASE, &[]);
        g.set(ctx, 0);
    }
}

/// Guest `0x43f68c`: releases the DirectDraw objects: [`DD_FIRST`] always (the global is left
/// set), then, if [`DD_OBJECT`] is set, the primary and back surfaces, [`DD_EXTRA`] and the
/// DirectDraw object itself, clearing each global.
#[port(0x43f68c, check = 0xd39d_f2a9, clobbers = "eax, eflags")]
pub fn release_all(ctx: &mut Ctx) {
    let first = DD_FIRST.get(ctx);
    if first != 0 {
        com(ctx, first, SLOT_RELEASE, &[]);
    }
    if DD_OBJECT.get(ctx) == 0 {
        return;
    }
    release_global(ctx, PRIMARY_SURFACE);
    release_global(ctx, BACK_SURFACE);
    release_global(ctx, DD_EXTRA);
    let dd = DD_OBJECT.get(ctx);
    com(ctx, dd, SLOT_RELEASE, &[]);
    DD_OBJECT.set(ctx, 0);
}

/// Guest `0x43f92a`: stores `byte` and `word` in [`VIDEO_BYTE`] and [`VIDEO_WORD`].
#[port(0x43f92a, abi = "eax=byte:u8, edx=word:u16", check = 0x64ee_4702)]
pub fn set_video_params(ctx: &mut Ctx, byte: u8, word: u16) {
    VIDEO_BYTE.set(ctx, byte);
    VIDEO_WORD.set(ctx, word);
}

/// Guest `0x440b63`: while the focus tile ([`FOCUS_TILE`], 0xffff for none) is at most 1000 ticks
/// old, writes the view origin that centres it (`x` to the word at `x_out`, `y` to `y_out`),
/// clamped to the map. Otherwise leaves both alone.
#[port(0x440b63, abi = "eax=x_out:u32, edx=y_out:u32", check = 0x093d_1e11, clobbers = "eax, edx, eflags")]
pub fn centre_view(ctx: &mut Ctx, x_out: u32, y_out: u32) {
    if TICK_COUNTER.get(ctx).wrapping_sub(FOCUS_TICK.get(ctx)) > 0x3e8 {
        return;
    }
    let tile = FOCUS_TILE.get(ctx) as i32;
    if tile == 0xffff {
        return;
    }
    let (w, h) = (VIEW_W.get(ctx) as i32, VIEW_H.get(ctx) as i32);
    let mut x = (tile % 0x100) - w / 2;
    let mut y = (tile >> 8) - h / 2;
    if x < 0 {
        x = 0;
    }
    x = x.min(MAP_WIDTH.get(ctx) as i32 - w);
    if y < 0 {
        y = 0;
    }
    y = y.min(MAP_HEIGHT.get(ctx) as i32 - h);
    ctx.wr16(x_out, x as u16);
    ctx.wr16(y_out, y as u16);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::port::testing::FlatBackend;
    use crate::port::{Backend, Fpu, Port};
    use crate::rules::Rules;

    /// Guest code address of COM slot `s` in the fake vtable.
    const METHODS: u32 = 0x0063_0000;
    const VTABLE: u32 = 0x0062_0000;

    type Answer = Box<dyn FnMut(u32, &[u32]) -> u32>;

    /// A flat backend whose guest calls (the COM methods) are answered by a closure from the slot.
    struct Guest {
        flat: FlatBackend,
        slots: Vec<u32>,
        rects: Vec<[u32; 4]>,
        answer: Answer,
    }

    impl Guest {
        fn new(answer: impl FnMut(u32, &[u32]) -> u32 + 'static) -> Guest {
            let mut flat = FlatBackend::default();
            for slot in (0..0x90).step_by(4) {
                flat.wr32(VTABLE + slot, METHODS + slot);
            }
            Guest { flat, slots: vec![], rects: vec![], answer: Box::new(answer) }
        }

        /// Makes `obj` a COM object using the fake vtable.
        fn object(&mut self, obj: u32) -> u32 {
            self.flat.wr32(obj, VTABLE);
            obj
        }
    }

    impl Mem for Guest {
        fn rd_bytes(&self, addr: u32, out: &mut [u8]) {
            self.flat.rd_bytes(addr, out);
        }
        fn wr_bytes(&mut self, addr: u32, data: &[u8]) {
            self.flat.wr_bytes(addr, data);
        }
    }

    impl Backend for Guest {
        fn host(&mut self) -> rl_host::Services<'_> {
            self.flat.host()
        }
        fn rules(&self) -> Rules {
            Rules::default()
        }
        fn native(&self, _addr: u32) -> Option<&'static Port> {
            None
        }
        fn call_guest(&mut self, addr: u32, regs: &mut crate::port::Regs, stack: &[u32]) -> Result<(), String> {
            let slot = addr - METHODS;
            self.slots.push(slot);
            if slot == SLOT_BLT_FAST {
                let r = stack[4];
                self.rects.push([0, 4, 8, 12].map(|o| self.flat.rd32(r + o)));
            }
            regs.eax = (self.answer)(slot, stack);
            Ok(())
        }
        fn fpu(&self) -> Fpu {
            self.flat.fpu()
        }
        fn set_fpu(&mut self, fpu: &Fpu) {
            self.flat.set_fpu(fpu);
        }
    }

    const SP: u32 = rl_mem::STACK_TOP - 0x100;

    #[test]
    fn com_passes_the_object_first() {
        let mut g = Guest::new(|slot, stack| {
            assert_eq!((slot, stack), (SLOT_RESTORE, &[0x600000, 7, 9][..]));
            42
        });
        let obj = g.object(0x600000);
        let mut ctx = Ctx::new(&mut g, SP);
        assert_eq!(com(&mut ctx, obj, SLOT_RESTORE, &[7, 9]), 42);
    }

    #[test]
    fn unlock_primary_restores_a_lost_surface() {
        let mut g = Guest::new(|slot, _| match slot {
            SLOT_IS_LOST => DDERR_SURFACELOST,
            _ => 0,
        });
        let s = g.object(0x600000);
        PRIMARY_SURFACE.set(&mut g, s);
        let mut ctx = Ctx::new(&mut g, SP);
        assert_eq!(unlock_primary(&mut ctx, 5), 1);
        assert_eq!(g.slots, [SLOT_IS_LOST, SLOT_RESTORE, SLOT_UNLOCK]);
    }

    #[test]
    fn unlock_primary_keeps_a_failure() {
        let mut g = Guest::new(|slot, _| if slot == SLOT_UNLOCK { 0x1234_5678 } else { 0 });
        let s = g.object(0x600000);
        PRIMARY_SURFACE.set(&mut g, s);
        let mut ctx = Ctx::new(&mut g, SP);
        assert_eq!(unlock_primary(&mut ctx, 5), 0x1234_5600);
        assert_eq!(g.slots, [SLOT_IS_LOST, SLOT_UNLOCK]);
    }

    #[test]
    fn unlock_back_counts_down_to_the_last_lock() {
        let mut g = Guest::new(|_, _| 0);
        let s = g.object(0x600000);
        BACK_SURFACE.set(&mut g, s);
        let mut ctx = Ctx::new(&mut g, SP);
        // Nothing locked, or a count that is not positive.
        assert_eq!(unlock_back(&mut ctx, 0x1234), 0x1200);
        BACK_LOCKED.set(&mut ctx, 1);
        BACK_LOCK_COUNT.set(&mut ctx, 0);
        assert_eq!(unlock_back(&mut ctx, 0x1234), 0x1200);
        // Two locks: the first release only counts down.
        BACK_LOCK_COUNT.set(&mut ctx, 2);
        assert_eq!(unlock_back(&mut ctx, 0x1234), 0x1201);
        assert_eq!(BACK_LOCK_COUNT.get(&ctx), 1);
        assert_eq!(unlock_back(&mut ctx, 0x1234), 1);
        assert_eq!((BACK_LOCK_COUNT.get(&ctx), BACK_LOCKED.get(&ctx)), (0, 0));
        assert_eq!(g.slots, [SLOT_IS_LOST, SLOT_UNLOCK]);
    }

    #[test]
    fn unlock_back_keeps_the_lock_when_unlock_fails() {
        let mut g = Guest::new(|slot, _| if slot == SLOT_UNLOCK { 0xabcd } else { 0 });
        let s = g.object(0x600000);
        BACK_SURFACE.set(&mut g, s);
        let mut ctx = Ctx::new(&mut g, SP);
        BACK_LOCKED.set(&mut ctx, 1);
        BACK_LOCK_COUNT.set(&mut ctx, 1);
        assert_eq!(unlock_back(&mut ctx, 0x1234), 0xab00);
        assert_eq!(BACK_LOCKED.get(&ctx), 1);
    }

    #[test]
    fn release_all_releases_in_order_and_clears() {
        let mut g = Guest::new(|_, _| 0);
        let objs = [0x600000, 0x600100, 0x600200, 0x600300, 0x600400];
        for o in objs {
            g.object(o);
        }
        let mut ctx = Ctx::new(&mut g, SP);
        // Without the DirectDraw object only the first is released, and its global stays.
        DD_FIRST.set(&mut ctx, objs[0]);
        release_all(&mut ctx);
        assert_eq!(DD_FIRST.get(&ctx), objs[0]);
        DD_OBJECT.set(&mut ctx, objs[1]);
        PRIMARY_SURFACE.set(&mut ctx, objs[2]);
        BACK_SURFACE.set(&mut ctx, 0);
        DD_EXTRA.set(&mut ctx, objs[3]);
        release_all(&mut ctx);
        assert_eq!(
            [DD_OBJECT.get(&ctx), PRIMARY_SURFACE.get(&ctx), DD_EXTRA.get(&ctx), DD_FIRST.get(&ctx)],
            [0, 0, 0, objs[0]]
        );
        assert_eq!(g.slots, [SLOT_RELEASE; 5]);
    }

    #[test]
    fn set_video_params_stores_both() {
        let mut g = FlatBackend::default();
        let mut ctx = g.ctx();
        set_video_params(&mut ctx, 3, 0x1234);
        assert_eq!((VIDEO_BYTE.get(&ctx), VIDEO_WORD.get(&ctx)), (3, 0x1234));
    }

    #[test]
    fn centre_view_clamps_to_the_map() {
        let mut g = FlatBackend::default();
        let mut ctx = g.ctx();
        let (xo, yo) = (0x600000, 0x600004);
        MAP_WIDTH.set(&mut ctx, 100);
        MAP_HEIGHT.set(&mut ctx, 80);
        VIEW_W.set(&mut ctx, 20);
        VIEW_H.set(&mut ctx, 10);
        TICK_COUNTER.set(&mut ctx, 2000);
        FOCUS_TICK.set(&mut ctx, 1500);
        FOCUS_TILE.set(&mut ctx, 0x2030);
        centre_view(&mut ctx, xo, yo);
        assert_eq!((ctx.rd16(xo), ctx.rd16(yo)), (0x30 - 10, 0x20 - 5));
        // Near the top left corner, then the bottom right.
        FOCUS_TILE.set(&mut ctx, 0x0201);
        centre_view(&mut ctx, xo, yo);
        assert_eq!((ctx.rd16(xo), ctx.rd16(yo)), (0, 0));
        FOCUS_TILE.set(&mut ctx, 0x4f63);
        centre_view(&mut ctx, xo, yo);
        assert_eq!((ctx.rd16(xo), ctx.rd16(yo)), (80, 70));
        // No focus, or a stale one: left alone.
        ctx.wr16(xo, 7);
        FOCUS_TILE.set(&mut ctx, 0xffff);
        centre_view(&mut ctx, xo, yo);
        FOCUS_TICK.set(&mut ctx, 0);
        FOCUS_TILE.set(&mut ctx, 0x2030);
        centre_view(&mut ctx, xo, yo);
        assert_eq!(ctx.rd16(xo), 7);
    }

    #[test]
    fn present_blits_the_view_and_the_strip() {
        let mut g = Guest::new(|_, _| 0);
        let p = g.object(0x600000);
        let b = g.object(0x600100);
        PRIMARY_SURFACE.set(&mut g, p);
        BACK_SURFACE.set(&mut g, b);
        VIEW_W.set(&mut g, 20);
        VIEW_H.set(&mut g, 17);
        VIEW_LIMIT_0.set(&mut g, 0x280);
        let mut ctx = Ctx::new(&mut g, SP);
        present(&mut ctx, 1);
        assert_eq!(g.rects, [[0, 0, 640, 544], [0, 0x220, 0x280, 0x258]]);
        // The large mode shifts the view by the signed top byte of the offset dword.
        g.rects.clear();
        g.flat.wr32(VIEW_OFFSET_DWORD, 0x0300_0000);
        VIEW_LIMIT_0.set(&mut g, 0x320);
        let mut ctx = Ctx::new(&mut g, SP);
        present(&mut ctx, 0);
        assert_eq!(g.rects, [[96, 96, 640 - 96, 544 - 96]]);
    }

    #[test]
    fn present_shakes_and_ages_the_amount() {
        let mut g = Guest::new(|_, _| 0);
        let p = g.object(0x600000);
        let b = g.object(0x600100);
        PRIMARY_SURFACE.set(&mut g, p);
        BACK_SURFACE.set(&mut g, b);
        VIEW_W.set(&mut g, 20);
        VIEW_H.set(&mut g, 17);
        g.flat.wr8(0x4e1c18, 13);
        g.flat.wr8(0x4e1c19, 2);
        SHAKE_AMOUNT.set(&mut g, 5);
        TICK_COUNTER.set(&mut g, 4);
        let mut ctx = Ctx::new(&mut g, SP);
        present(&mut ctx, 0);
        assert_eq!((SHAKE_INDEX.get(&ctx), SHAKE_AMOUNT.get(&ctx)), (1, 4));
        TICK_COUNTER.set(&mut ctx, 5);
        present(&mut ctx, 0);
        assert_eq!((SHAKE_INDEX.get(&ctx), SHAKE_AMOUNT.get(&ctx)), (2, 4));
        assert_eq!(g.rects, [[0, 3, 640, 544], [0, 2, 640, 544]]);
    }

    #[test]
    fn present_retries_while_drawing_and_restores_when_lost() {
        let mut blits = 0;
        let mut g = Guest::new(move |slot, _| match slot {
            SLOT_BLT_FAST => {
                blits += 1;
                match blits {
                    1 => DDERR_WASSTILLDRAWING,
                    2 => DDERR_SURFACELOST,
                    3 => 0x77,
                    _ => 0,
                }
            }
            _ => 0,
        });
        let p = g.object(0x600000);
        let b = g.object(0x600100);
        PRIMARY_SURFACE.set(&mut g, p);
        BACK_SURFACE.set(&mut g, b);
        let mut ctx = Ctx::new(&mut g, SP);
        // Busy once, then lost: the restore succeeds and the blit is not retried.
        present(&mut ctx, 0);
        assert_eq!(g.slots, [SLOT_BLT_FAST, SLOT_BLT_FAST, SLOT_RESTORE]);
        // Any other error is dropped.
        g.slots.clear();
        let mut ctx = Ctx::new(&mut g, SP);
        present(&mut ctx, 0);
        assert_eq!(g.slots, [SLOT_BLT_FAST]);
    }

    #[test]
    fn present_gives_up_when_restore_fails() {
        let mut g = Guest::new(|slot, _| match slot {
            SLOT_BLT_FAST => DDERR_SURFACELOST,
            _ => 1,
        });
        let p = g.object(0x600000);
        let b = g.object(0x600100);
        PRIMARY_SURFACE.set(&mut g, p);
        BACK_SURFACE.set(&mut g, b);
        let mut ctx = Ctx::new(&mut g, SP);
        present(&mut ctx, 1);
        // The second blit follows the first even though the first failed.
        assert_eq!(g.slots, [SLOT_BLT_FAST, SLOT_RESTORE, SLOT_BLT_FAST, SLOT_RESTORE]);
    }
}
