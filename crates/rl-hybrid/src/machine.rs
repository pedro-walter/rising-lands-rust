//! Guest machine: Unicorn CPU, memory map, import stubs and the run loop.
//!
//! Imported functions are replaced by tiny `ret N` stubs. A code hook on the stub
//! region runs the host implementation, so stdcall cleanup happens in guest code.
//! Anything that must transfer control (calling a window procedure, exiting) is
//! recorded as a [`Action`], the CPU is stopped, and the driver in [`Machine::run`]
//! performs it and resumes.

use crate::{com, pe, vfs::Vfs, win32};
use std::{
    collections::{HashMap, VecDeque},
    error::Error,
    path::Path,
    time::Instant,
};
use unicorn_engine::{Arch, HookType, Mode, Prot, RegisterX86, Unicorn, uc_error};

pub const STUB_BASE: u32 = 0x7f00_0000;
pub const STUB_SIZE: u32 = 0x10000;
/// Return address pushed for guest callbacks; hitting it resumes the interrupted stub.
pub const TRAMP: u32 = STUB_BASE;
use rl_mem::{IMAGE_END, STACK_SIZE, STACK_TOP};
/// Guest addresses in the original code: where a sound is loaded into a buffer, and where one is requested.
const SOUND_LOAD: u32 = 0x48aad4;
const SOUND_REQUEST: u32 = 0x48aa79;
pub use rl_host::heap::{HEAP_BASE, HEAP_SIZE};

pub type Uc<'a> = Unicorn<'a, State>;

pub struct Stub {
    pub name: String,
}

pub enum Action {
    /// Run a guest function, then resume the stub that asked for it.
    Call {
        target: u32,
        args: Vec<u32>,
        resume: u32,
        set_eax: Option<u32>,
        rest: Vec<(u32, Vec<u32>)>,
        temps: Vec<u32>,
    },
    /// Resume execution at `pc` (return from a callback).
    Resume {
        pc: u32,
        set_eax: Option<u32>,
    },
    Exit(u32),
    /// A resumable port yielded ([`crate::resume`]): the next step resumes it.
    Continue,
}

/// A guest callback in progress: what to run next and where to resume afterwards.
pub struct Frame {
    pub resume: u32,
    pub set_eax: Option<u32>,
    pub rest: Vec<(u32, Vec<u32>)>,
    /// Guest memory to free once the whole sequence is done.
    pub temps: Vec<u32>,
}

impl Action {
    /// Runs one guest function and then resumes the stub at `resume`.
    pub fn call(target: u32, args: Vec<u32>, resume: u32, set_eax: Option<u32>) -> Action {
        Action::Call { target, args, resume, set_eax, rest: Vec::new(), temps: Vec::new() }
    }
}

pub struct Msg {
    pub hwnd: u32,
    pub message: u32,
    pub wparam: u32,
    pub lparam: u32,
}

pub use rl_host::win32::Window;

pub struct State {
    pub stubs: Vec<Stub>,
    pub heap: rl_host::heap::Heap,
    pub pending: Option<Action>,
    pub skip_once: Option<u32>,
    /// Stub whose host handler just ran; a timeout can stop the CPU before the stub's `ret`.
    pub last_hooked: Option<u32>,
    /// A native replacement hook is installed (P2-01): [`Machine::step`] then refuses time slices.
    pub native_hooks: bool,
    /// The `#[port]` functions hooked on this machine (`native::install`).
    pub natives: crate::native::Natives,
    /// Rules profile handed to ported code (`docs/FIXES.md`).
    pub rules: rl_game::rules::Rules,
    /// Nesting depth of `native::call_guest` calls in progress (P2-01, `docs/HYBRID.md` §2).
    pub nested_depth: u32,
    /// The first `native::call_guest` failure. Sticky: [`Machine::step`] returns it as an error
    /// from then on, even if the hook that saw it carried on or called `emu_stop`.
    pub nested_failure: Option<String>,
    /// The port whose entry hook stopped the CPU; `native::run_pending_port` runs it.
    pub pending_port: Option<&'static rl_game::port::Port>,
    pub frames: Vec<Frame>,
    pub vfs: Vfs,
    pub win: rl_host::win32::WindowTable,
    pub msgs: VecDeque<Msg>,
    pub quit: bool,
    pub start: Instant,
    pub tls: Vec<u32>,
    pub last_error: u32,
    /// Message boxes and file reads of the Win32 imports, until [`crate::win32::flush_notices`].
    pub notices: rl_host::win32::Notices,
    pub com: com::Com,
    pub ui: crate::input::Ui,
    pub mixer: crate::audio::Shared,
    /// Handles, file searches, the MCI CD device and the movies of the Win32 imports.
    pub objects: rl_host::win32::Objects,
    pub cursor: (i32, i32),
    pub keys: [bool; 256],
    /// Minimum host time between two game-loop passes (the original loop was uncapped).
    pub frame_interval: std::time::Duration,
    /// F1-F4 game speed multiplier applied on top of `frame_interval`.
    pub speed: f64,
    /// Set while the click flag has been seen (see `scroll_click_assist`).
    pub click_aligned: bool,
    /// The edge-scroll switch is off and the map is showing: `GetCursorPos` keeps the pointer off the screen edges.
    pub block_edges: bool,
    /// The game asked for the system pointer (`ShowCursor(1)`): it is outside the inner map area.
    pub sys_cursor: bool,
    /// What the last `GetCursorPos` returned (after clamping).
    pub reported_cursor: (i32, i32),
    /// Debug console: finish buildings the moment they are placed.
    pub instant_build: bool,
    pub next_frame: Instant,
    pub log_calls: bool,
    pub api_counts: HashMap<String, u64>,
    pub ini: rl_host::ini::IniCache,
    /// Set when the guest yielded on an empty message pump (`PeekMessageA` / `GetMessageA`).
    pub yielded_idle: bool,
    /// Game-loop passes so far (empty message polls); scripts in a window count these.
    pub idle_frames: u64,
    /// Fixture capture (`RL_CAPTURE`, [`crate::capture`]).
    pub capture: Option<Box<crate::capture::Capture>>,
    /// Lockstep mode: virtual clock, recording, replay, state hashes ([`crate::lockstep`]).
    pub lockstep: Option<Box<crate::lockstep::Lockstep>>,
    /// Steps native code stood in for (`rl_host::Services::skipped_steps`): the lockstep counter
    /// adds them before its next step and drops them at the end of a frame
    /// ([`crate::lockstep::before_step`]).
    pub skipped_steps: u32,
    /// Executed guest basic blocks (`RL_COVERAGE`, [`crate::coverage`]).
    pub coverage: Option<Box<crate::coverage::Coverage>>,
    /// Import stub census (`RL_STUBS`, [`crate::stubs`]).
    pub stub_census: Option<Box<crate::stubs::Census>>,
    /// The two-copy multiplayer trace (`RL_MP_TRACE`, [`crate::mp`]).
    pub mp_trace: Option<Box<crate::mp::Trace>>,
    /// Keeping network peers in step (MP-02, [`crate::netsync`]).
    pub netsync: crate::netsync::Netsync,
    /// What the next imports answer instead of the host ([`crate::synthetic`]).
    pub scripted: VecDeque<crate::synthetic::Answer>,
    /// Guest memory the host allocated: the image, the heap and the stubs ([`HostRam`]).
    pub ram: Vec<HostRam>,
}

/// Guest memory allocated by the host and handed to Unicorn (`mem_map_ptr`), so that the state
/// hash can read it in place instead of copying it out every frame. It behaves exactly like
/// memory Unicorn allocates itself (zeroed, all permissions). Freed after Unicorn is closed:
/// it lives in [`State`], which the emulator drops last.
pub struct HostRam {
    base: u32,
    ptr: std::ptr::NonNull<u8>,
    layout: std::alloc::Layout,
}

// SAFETY: plain memory; the guest touches it only through the Unicorn instance that owns the
// `State` holding it, on that instance's thread.
unsafe impl Send for HostRam {}

impl HostRam {
    /// Allocates `len` zeroed bytes for `[base, base + len)` and maps them into `uc`.
    pub fn map(uc: &mut Uc, base: u32, len: u32) -> Result<(), String> {
        let layout = std::alloc::Layout::from_size_align(len as usize, 0x1000).map_err(|e| e.to_string())?;
        // SAFETY: `len` is non-zero (Unicorn refuses an empty map before the pointer is used).
        let ptr = std::ptr::NonNull::new(unsafe { std::alloc::alloc_zeroed(layout) })
            .ok_or_else(|| format!("out of memory for {len:#x} bytes at {base:#x}"))?;
        let ram = HostRam { base, ptr, layout };
        // SAFETY: the memory stays allocated until `uc` is closed (see the type's doc).
        unsafe { uc.mem_map_ptr(base as u64, len as u64, Prot::ALL, ptr.as_ptr().cast()) }
            .map_err(|e| format!("map {base:#x}: {e:?}"))?;
        uc.get_data_mut().ram.push(ram);
        Ok(())
    }

    /// The guest bytes `[lo, hi)`, if this block holds all of them. Valid while the guest is
    /// stopped (in a hook or between runs), which is whenever the host has a `&State`.
    pub fn get(&self, lo: u32, hi: u32) -> Option<&[u8]> {
        let end = self.base as u64 + self.layout.size() as u64;
        if lo < self.base || lo > hi || hi as u64 > end {
            return None;
        }
        // SAFETY: inside the allocation; no guest code runs while the slice is borrowed.
        Some(unsafe {
            std::slice::from_raw_parts(self.ptr.as_ptr().add((lo - self.base) as usize), (hi - lo) as usize)
        })
    }
}

impl HostRam {
    /// [`HostRam::get`], writable.
    fn get_mut(&mut self, lo: u32, hi: u32) -> Option<&mut [u8]> {
        self.get(lo, hi)?;
        // SAFETY: as in `get`, and `&mut self` keeps every other host reference away.
        Some(unsafe {
            std::slice::from_raw_parts_mut(self.ptr.as_ptr().add((lo - self.base) as usize), (hi - lo) as usize)
        })
    }
}

/// The [`HostRam`] blocks as guest memory, for host services that work on the guest's memory (the
/// DirectDraw surfaces, the sound buffers) while the rest of [`State`] is borrowed too. Only for data: a write here
/// does not drop Unicorn's translation of code already run. What is outside the blocks (the
/// stack) reads 0 and is not written.
pub struct GuestRam<'a> {
    pub ram: &'a mut [HostRam],
    /// Told of the writes, as of an import's ([`note_host_write`]).
    pub capture: &'a mut Option<Box<crate::capture::Capture>>,
}

impl rl_mem::Mem for GuestRam<'_> {
    fn rd_bytes(&self, addr: u32, out: &mut [u8]) {
        let hi = addr.wrapping_add(out.len() as u32);
        match self.ram.iter().find_map(|r| r.get(addr, hi)) {
            Some(b) => out.copy_from_slice(b),
            None => out.fill(0),
        }
    }

    fn wr_bytes(&mut self, addr: u32, data: &[u8]) {
        let hi = addr.wrapping_add(data.len() as u32);
        if let Some(b) = self.ram.iter_mut().find_map(|r| r.get_mut(addr, hi)) {
            b.copy_from_slice(data);
        }
        if let Some(c) = self.capture.as_mut() {
            c.host_write(addr, data);
        }
    }
}

impl Drop for HostRam {
    fn drop(&mut self) {
        // SAFETY: allocated in `map` with this layout.
        unsafe { std::alloc::dealloc(self.ptr.as_ptr(), self.layout) }
    }
}

impl State {
    pub fn new(install: &Path, disc: &Path, userdir: &Path) -> State {
        State {
            stubs: Vec::new(),
            heap: Default::default(),
            pending: None,
            skip_once: None,
            last_hooked: None,
            native_hooks: false,
            natives: Default::default(),
            rules: Default::default(),
            nested_depth: 0,
            nested_failure: None,
            pending_port: None,
            frames: Vec::new(),
            vfs: Vfs::new(install.to_path_buf(), disc.to_path_buf(), userdir.to_path_buf()),
            win: Default::default(),
            msgs: VecDeque::new(),
            quit: false,
            start: Instant::now(),
            tls: vec![0; 64],
            last_error: 0,
            notices: Default::default(),
            com: com::Com::default(),
            ui: Default::default(),
            mixer: Default::default(),
            objects: Default::default(),
            cursor: (0, 0),
            keys: [false; 256],
            frame_interval: std::time::Duration::from_secs_f64(
                1.0 / std::env::var("RL_FPS")
                    .ok()
                    .and_then(|v| v.parse::<f64>().ok())
                    .filter(|f| *f > 0.0)
                    .unwrap_or(30.0),
            ),
            speed: 1.0,
            click_aligned: false,
            block_edges: false,
            sys_cursor: false,
            reported_cursor: (-1, -1),
            instant_build: false,
            next_frame: Instant::now(),
            log_calls: std::env::var_os("RL_LOG_CALLS").is_some(),
            api_counts: HashMap::new(),
            ini: Default::default(),
            yielded_idle: false,
            idle_frames: 0,
            capture: None,
            lockstep: None,
            skipped_steps: 0,
            coverage: None,
            stub_census: None,
            mp_trace: None,
            netsync: Default::default(),
            scripted: VecDeque::new(),
            ram: Vec::new(),
        }
    }

    /// First-fit allocation from the guest heap (the memory may be dirty; see [`zeroed_alloc`]).
    pub fn alloc(&mut self, size: u32) -> u32 {
        self.heap.alloc(size)
    }

    pub fn free(&mut self, addr: u32) {
        self.heap.free(addr)
    }

    /// The host services over this machine's state (ports and import shims share them).
    pub fn services(&mut self) -> rl_host::Services<'_> {
        let win32 = rl_host::win32::Imports {
            vfs: &mut self.vfs,
            last_error: &mut self.last_error,
            notices: &mut self.notices,
            ini: &mut self.ini,
            clock: Box::new(MachineClock { lockstep: &mut self.lockstep, start: self.start }),
            win: &mut self.win,
            cd: &self.mixer,
            objects: &mut self.objects,
            cursor: &mut self.cursor,
            reported_cursor: &mut self.reported_cursor,
            block_edges: self.block_edges,
        };
        let ram = GuestRam { ram: &mut self.ram, capture: &mut self.capture };
        let guest = rl_host::com::Guest::new(&mut self.com.table, ram);
        let ddraw = rl_host::ddraw::Host { objects: &mut self.com.ddraw, guest: guest.clone() };
        let dsound = rl_host::dsound::Host { objects: &mut self.com.dsound, mixer: &self.mixer, guest: guest.clone() };
        let dplay = rl_host::dplay::Host { objects: &mut self.com.dplay, guest, ui: &mut self.ui };
        rl_host::Services {
            heap: &mut self.heap,
            win32: Box::new(win32),
            ddraw: Box::new(ddraw),
            dsound: Box::new(dsound),
            dplay: Box::new(dplay),
            skipped_steps: &mut self.skipped_steps,
        }
    }

    /// The DirectDraw service over this machine's state, and the guest heap its objects go on.
    pub fn ddraw(&mut self) -> (rl_host::ddraw::Host<'_, GuestRam<'_>>, &mut rl_host::heap::Heap) {
        let ram = GuestRam { ram: &mut self.ram, capture: &mut self.capture };
        let guest = rl_host::com::Guest::new(&mut self.com.table, ram);
        (rl_host::ddraw::Host { objects: &mut self.com.ddraw, guest }, &mut self.heap)
    }

    /// The DirectSound service, as [`State::ddraw`].
    pub fn dsound(&mut self) -> (rl_host::dsound::Host<'_, GuestRam<'_>>, &mut rl_host::heap::Heap) {
        let ram = GuestRam { ram: &mut self.ram, capture: &mut self.capture };
        let guest = rl_host::com::Guest::new(&mut self.com.table, ram);
        (rl_host::dsound::Host { objects: &mut self.com.dsound, mixer: &self.mixer, guest }, &mut self.heap)
    }

    /// The DirectPlay service, as [`State::ddraw`].
    pub fn dplay(&mut self) -> (rl_host::dplay::Host<'_, GuestRam<'_>>, &mut rl_host::heap::Heap) {
        let ram = GuestRam { ram: &mut self.ram, capture: &mut self.capture };
        let guest = rl_host::com::Guest::new(&mut self.com.table, ram);
        (rl_host::dplay::Host { objects: &mut self.com.dplay, guest, ui: &mut self.ui }, &mut self.heap)
    }

    /// The Win32 imports over this machine's state.
    pub fn win32(&mut self) -> rl_host::win32::Imports<'_> {
        rl_host::win32::Imports {
            vfs: &mut self.vfs,
            last_error: &mut self.last_error,
            notices: &mut self.notices,
            ini: &mut self.ini,
            clock: Box::new(MachineClock { lockstep: &mut self.lockstep, start: self.start }),
            win: &mut self.win,
            cd: &self.mixer,
            objects: &mut self.objects,
            cursor: &mut self.cursor,
            reported_cursor: &mut self.reported_cursor,
            block_edges: self.block_edges,
        }
    }

    pub fn new_handle(&mut self) -> u32 {
        self.objects.new_handle()
    }
}

pub struct Machine {
    /// The resumable port in progress, if any: it has the CPU when the next step starts. Before
    /// `uc`, so that it is dropped (unwound) first.
    pub(crate) task: Option<crate::resume::Task>,
    /// The stack of the last one, to use again.
    pub(crate) spare_stack: Option<corosensei::stack::DefaultStack>,
    pub uc: Uc<'static>,
    pc: u32,
}

/// `timeGetTime` / `GetTickCount`: the lockstep clock when a lockstep session runs, else the
/// milliseconds since the machine started.
struct MachineClock<'a> {
    lockstep: &'a mut Option<Box<crate::lockstep::Lockstep>>,
    start: Instant,
}

impl rl_host::win32::Clock for MachineClock<'_> {
    fn now_ms(&mut self) -> u32 {
        match self.lockstep.as_mut() {
            Some(ls) => ls.tick(),
            None => self.start.elapsed().as_millis() as u32,
        }
    }
}

/// Allocates guest memory and clears it.
pub fn zeroed_alloc(uc: &mut Uc, size: u32) -> u32 {
    let a = uc.get_data_mut().alloc(size);
    let n = uc.get_data().heap.size(a).expect("just allocated");
    wr_bytes(uc, a, &vec![0u8; n as usize]);
    a
}

pub fn rd32(uc: &Uc, addr: u32) -> u32 {
    let mut b = [0u8; 4];
    uc.mem_read(addr as u64, &mut b).unwrap_or_else(|e| panic!("read32 {addr:#x}: {e:?}"));
    u32::from_le_bytes(b)
}

pub fn wr32(uc: &mut Uc, addr: u32, v: u32) {
    uc.mem_write(addr as u64, &v.to_le_bytes()).unwrap_or_else(|e| panic!("write32 {addr:#x}: {e:?}"));
    note_host_write(uc, addr, &v.to_le_bytes());
}

/// Tells a capture that is collecting an import's writes about this one.
fn note_host_write(uc: &mut Uc, addr: u32, b: &[u8]) {
    if let Some(c) = uc.get_data_mut().capture.as_mut() {
        c.host_write(addr, b);
    }
}

#[cfg(any(test, feature = "testing"))]
pub fn wr16(uc: &mut Uc, addr: u32, v: u16) {
    uc.mem_write(addr as u64, &v.to_le_bytes()).unwrap_or_else(|e| panic!("write16 {addr:#x}: {e:?}"));
}

pub fn rd_bytes(uc: &Uc, addr: u32, n: usize) -> Vec<u8> {
    let mut b = vec![0u8; n];
    uc.mem_read(addr as u64, &mut b).unwrap_or_else(|e| panic!("read {addr:#x}+{n}: {e:?}"));
    b
}

pub fn wr_bytes(uc: &mut Uc, addr: u32, b: &[u8]) {
    uc.mem_write(addr as u64, b).unwrap_or_else(|e| panic!("write {addr:#x}+{}: {e:?}", b.len()));
    note_host_write(uc, addr, b);
}

pub fn rd_cstr(uc: &Uc, addr: u32) -> String {
    if addr == 0 {
        return String::new();
    }
    let mut out = Vec::new();
    let mut a = addr;
    loop {
        let mut b = [0u8; 1];
        if uc.mem_read(a as u64, &mut b).is_err() || b[0] == 0 || out.len() > 4096 {
            break;
        }
        out.push(b[0]);
        a += 1;
    }
    out.iter().map(|&c| c as char).collect()
}

pub fn reg(uc: &Uc, r: RegisterX86) -> u32 {
    uc.reg_read(r).unwrap() as u32
}

pub fn set_reg(uc: &mut Uc, r: RegisterX86, v: u32) {
    uc.reg_write(r, v as u64).unwrap();
}

/// Writes a NUL-terminated string into a guest buffer of `cap` bytes.
pub fn wr_cstr(uc: &mut Uc, addr: u32, s: &str, cap: usize) -> usize {
    let bytes: Vec<u8> = s.chars().map(|c| c as u32 as u8).take(cap.saturating_sub(1)).collect();
    wr_bytes(uc, addr, &bytes);
    wr_bytes(uc, addr + bytes.len() as u32, &[0]);
    bytes.len()
}

/// Fixes to the game's own code. Each one is only applied when the original bytes are there.
/// `docs/FIXES.md`: F03 (building accessor), F06 (silent tech theft), F04 (action queue cap).
fn apply_patches(uc: &mut Uc) {
    // F03 (docs/FIXES.md): `FUN_0041a4f4(building)` returns `buildings[building].kind` (stride 0x114 at 0x49a0c8) with
    // no range check. The "building under the cursor" word is 0xffff when nothing is there, so
    // the thief's steal action read far outside the table and crashed when the pointer moved over
    // anything that is not a building. Out of range now answers 0xff, which no caller matches.
    const ORIG: [u8; 8] = [0x52, 0x31, 0xd2, 0x66, 0x89, 0xc2, 0x89, 0xd0];
    const NEW: [u8; 31] = [
        0x0f, 0xb7, 0xc0, // movzx eax, ax
        0x3d, 0xe8, 0x03, 0x00, 0x00, // cmp eax, 1000
        0x73, 0x0d, // jae bad
        0x69, 0xc0, 0x14, 0x01, 0x00, 0x00, // imul eax, eax, 0x114
        0x8a, 0x80, 0xd0, 0xa0, 0x49, 0x00, // mov al, [eax+0x49a0d0]
        0xc3, // ret
        0xb0, 0xff, // bad: mov al, 0xff
        0xc3, // ret
        0x90, 0x90, 0x90, 0x90, 0x90,
    ];
    let mut cur = [0u8; 8];
    if uc.mem_read(0x41a4f4, &mut cur).is_ok() && cur == ORIG {
        wr_bytes(uc, 0x41a4f4, &NEW);
    } else {
        eprintln!("warning: building accessor patch not applied (different RISING.EXE?)");
    }
    patch_silent_tech_theft(uc);
    patch_action_queue_cap(uc);
}

/// F04 (docs/FIXES.md). The black clan's pending-action queue (`0x50ae80` count, 16-byte records from `0x50ae84`, see
/// `docs/AI.md`) accepts up to 50 records, but the wave table (`0x50af84`) starts at record 16. Once more than
/// 16 squads are active the records overwrite the table, and the next waves spawn whatever bytes they find
/// there: hundreds of bunkers, druids and helicopters, clogging the pathfinder. Both capacity checks
/// (`cmp edi, 0x32` at 0x47aad2 and `cmp [0x50ae80], 0x32` at 0x47ab1a) now stop at 16.
fn patch_action_queue_cap(uc: &mut Uc) {
    const SITES: [(u32, &[u8]); 2] =
        [(0x47aad2, &[0x83, 0xff, 0x32]), (0x47ab1a, &[0x83, 0x3d, 0x80, 0xae, 0x50, 0x00, 0x32])];
    for (addr, orig) in SITES {
        let mut cur = vec![0u8; orig.len()];
        if uc.mem_read(addr as u64, &mut cur).is_ok() && cur == orig {
            wr_bytes(uc, addr + orig.len() as u32 - 1, &[16]);
        } else {
            eprintln!("warning: action queue cap patch not applied at {addr:#x} (different RISING.EXE?)");
        }
    }
}

/// F05 (docs/FIXES.md). Rebuilds the wave table (`0x50af84`: 16 groups x 26 unit types of counts, `0x50b124`: units per group) from
/// `MONSTRE.INI` the way `FUN_0047a601` does. Saved games store the table as it was in memory, so saves made
/// after the queue overflow above carry a corrupted one; this runs right after the loader read it.
pub fn rebuild_wave_table(uc: &mut Uc) {
    const TABLE: u32 = 0x50af84;
    const SIZES: u32 = 0x50b124;
    const KINDS: u32 = 0x498400; // group value -> unit type
    let mut table = [0u8; 16 * 26];
    let mut sizes = [0u8; 16];
    for g in 0..16usize {
        let Some(list) = win32::profile_value(uc, ".\\monstre.ini", "GENERAL", &format!("GROUPE{g:02}")) else {
            continue;
        };
        for v in list.split(',').filter_map(|t| t.trim().parse::<u8>().ok()) {
            let kind = rd_bytes(uc, KINDS + v as u32, 1)[0] as usize;
            if kind < 26 {
                table[g * 26 + kind] = table[g * 26 + kind].wrapping_add(1);
                sizes[g] = sizes[g].wrapping_add(1);
            }
        }
    }
    wr_bytes(uc, TABLE, &table);
    wr_bytes(uc, SIZES, &sizes);
}

/// F06 (docs/FIXES.md). A technology theft whose roll succeeds only does something when the thief's clan has fewer
/// items than the victim in the victim's current area (`docs/THIEF.md`); otherwise the thief is
/// spent and the player gets no message at all. The `cmp si, ax; jae` at 0x4562f3 that skips the
/// success message now goes through a stub in the zero padding at the end of the code that shows
/// message 503 ("nothing to steal", added to EVENTS.INI by `Vfs::TEXT_FIXES`) to the thief's owner.
fn patch_silent_tech_theft(uc: &mut Uc) {
    const SITE: u32 = 0x4562f3;
    const FALL: u32 = 0x4562f8; // the success path
    const SKIP: u32 = 0x456324; // after the theft
    const CAVE: u32 = 0x493a40;
    const SHOW: u32 = 0x46994b;
    let rel = |from: u32, to: u32| to.wrapping_sub(from).to_le_bytes();
    let mut cur = [0u8; 5];
    let mut pad = [0xffu8; 48];
    let ok = uc.mem_read(SITE as u64, &mut cur).is_ok()
        && cur == [0x66, 0x39, 0xc6, 0x73, 0x2c]
        && uc.mem_read(CAVE as u64, &mut pad).is_ok()
        && pad.iter().all(|&b| b == 0);
    if !ok {
        eprintln!("warning: silent tech theft patch not applied (different RISING.EXE?)");
        return;
    }
    let mut stub = vec![
        0x66, 0x39, 0xc6, // cmp si, ax
        0x72, 0x20, // jb fall: the thief's clan is behind, steal as before
        0x8a, 0x44, 0x24, 0x5c, // mov al, [esp+0x5c]   thief's clan
        0x3a, 0x05, 0x41, 0x80, 0x50, 0x00, // cmp al, [0x508041]   local player?
        0x75, 0x0f, // jne skip
        0xba, 0xf7, 0x01, 0x00, 0x00, // mov edx, 503
        0xb8, 0x0a, 0x00, 0x00, 0x00, // mov eax, 10
        0xe8, // call show_message
    ];
    stub.extend(rel(CAVE + stub.len() as u32 + 4, SHOW));
    stub.push(0xe9); // skip: jmp SKIP
    stub.extend(rel(CAVE + stub.len() as u32 + 4, SKIP));
    stub.push(0xe9); // fall: jmp FALL
    stub.extend(rel(CAVE + stub.len() as u32 + 4, FALL));
    wr_bytes(uc, CAVE, &stub);
    let mut jmp = vec![0xe9];
    jmp.extend(rel(SITE + 5, CAVE));
    wr_bytes(uc, SITE, &jmp);
}

impl Machine {
    /// A machine with the ported functions that `RL_NATIVE` selects (default: all).
    pub fn new(exe: &Path, install: &Path, disc: &Path, userdir: &Path) -> Result<Machine, Box<dyn Error>> {
        let sel = crate::native::selection_from_env()?;
        Machine::with_natives(exe, install, disc, userdir, &sel)
    }

    /// A machine with the ported functions in `natives` hooked (`docs/ARCHITECTURE.md`).
    pub fn with_natives(
        exe: &Path,
        install: &Path,
        disc: &Path,
        userdir: &Path,
        natives: &rl_game::port::Selection,
    ) -> Result<Machine, Box<dyn Error>> {
        let bytes = std::fs::read(exe)?;
        let img = pe::load(&bytes)?;
        let state = State::new(install, disc, userdir);
        let mut uc = Unicorn::new_with_data(Arch::X86, Mode::MODE_32, state).map_err(|e| format!("unicorn: {e:?}"))?;
        let map = |uc: &mut Uc, a: u32, s: u32| {
            uc.mem_map(a as u64, s as u64, Prot::ALL).map_err(|e| format!("map {a:#x}: {e:?}"))
        };
        // The image and the heap are host memory, which the state hash reads in place (`HostRam`);
        // the stubs too, as a host service adds an interface's (`rl_host::com`).
        HostRam::map(&mut uc, img.base, (img.size + 0xfff) & !0xfff)?;
        for (a, d) in &img.chunks {
            wr_bytes(&mut uc, *a, d);
        }
        apply_patches(&mut uc);
        // F03 (docs/FIXES.md): the building table (0x49a0c8, stride 0x114) is indexed by 16-bit ids that may be 0xffff
        // ("none") with no range check in dozens of accessors; zeroed pages up to the end of what
        // such an index can reach turn those reads into harmless zeros instead of a fault.
        let tail = (img.base + img.size + 0xfff) & !0xfff;
        map(&mut uc, tail, IMAGE_END - tail)?;
        map(&mut uc, STACK_TOP - STACK_SIZE, STACK_SIZE)?;
        HostRam::map(&mut uc, HEAP_BASE, HEAP_SIZE)?;
        HostRam::map(&mut uc, STUB_BASE, STUB_SIZE)?;
        wr_bytes(&mut uc, TRAMP, &[0xc3]);

        // One stub per import; `ret N` pops the stdcall arguments.
        let mut next = STUB_BASE + 16;
        for imp in &img.imports {
            let (bytes, cdecl) = win32::arg_bytes(&imp.dll, &imp.name);
            let code: Vec<u8> = if cdecl { vec![0xc3] } else { vec![0xc2, bytes as u8, (bytes >> 8) as u8] };
            wr_bytes(&mut uc, next, &code);
            wr32(&mut uc, imp.slot, next);
            let idx = uc.get_data().stubs.len();
            uc.get_data_mut().stubs.push(Stub { name: imp.name.clone() });
            assert_eq!(idx as u32 * 16 + STUB_BASE + 16, next);
            next += 16;
        }
        uc.get_data_mut().com.table.next_stub = next;
        // Flat GDT so guest code that saves and restores segment registers works.
        const GDT: u32 = 0x7e00_0000;
        const TEB: u32 = GDT + 0x2000;
        map(&mut uc, GDT, 0x4000)?;
        let desc = |base: u32, limit: u32, access: u64, flags: u64| -> u64 {
            (limit as u64 & 0xffff)
                | ((base as u64 & 0xff_ffff) << 16)
                | (access << 40)
                | (((limit as u64 >> 16) & 0xf) << 48)
                | (flags << 52)
                | ((base as u64 >> 24) << 56)
        };
        let descs = [0, desc(0, 0xfffff, 0x9a, 0xc), desc(0, 0xfffff, 0x92, 0xc), desc(TEB, 0xfff, 0x92, 0x4)];
        for (i, d) in descs.iter().enumerate() {
            wr_bytes(&mut uc, GDT + i as u32 * 8, &d.to_le_bytes());
        }
        // Minimal TEB: SEH chain end, stack bounds, self pointer.
        wr32(&mut uc, TEB, 0xffff_ffff);
        wr32(&mut uc, TEB + 4, STACK_TOP);
        wr32(&mut uc, TEB + 8, STACK_TOP - STACK_SIZE);
        wr32(&mut uc, TEB + 0x18, TEB);
        let mut mmr = [0u8; 24];
        mmr[8..16].copy_from_slice(&(GDT as u64).to_le_bytes());
        mmr[16..20].copy_from_slice(&0x1fu32.to_le_bytes());
        uc.reg_write_long(RegisterX86::GDTR, &mmr).map_err(|e| format!("gdtr: {e:?}"))?;
        for (r, sel) in [
            (RegisterX86::CS, 0x08u64),
            (RegisterX86::DS, 0x10),
            (RegisterX86::ES, 0x10),
            (RegisterX86::SS, 0x10),
            (RegisterX86::FS, 0x18),
            (RegisterX86::GS, 0x10),
        ] {
            uc.reg_write(r, sel).map_err(|e| format!("seg {r:?}: {e:?}"))?;
        }
        set_reg(&mut uc, RegisterX86::ESP, STACK_TOP - 0x100);

        uc.add_code_hook(STUB_BASE as u64, (STUB_BASE + STUB_SIZE) as u64, |uc, addr, _| on_stub(uc, addr as u32))
            .map_err(|e| format!("hook: {e:?}"))?;
        // F16 (docs/FIXES.md): the game's sound loader (`FUN_0048aad4`, EDX = the bank, EBX = the channel record that starts with the
        // request key) runs right before it creates the buffer.
        uc.add_code_hook(SOUND_LOAD as u64, SOUND_LOAD as u64, |uc, _, _| {
            // Some callers arrive with a small non-pointer in EBX (seen: 1); treat those as an unknown key.
            let mut k = [0u8; 4];
            let key =
                if uc.mem_read(reg(uc, RegisterX86::EBX) as u64, &mut k).is_ok() { u32::from_le_bytes(k) } else { 0 };
            let kind = crate::audio::Kind::of_sound(reg(uc, RegisterX86::EDX), key);
            uc.get_data_mut().com.dsound.next_kind = kind;
        })
        .map_err(|e| format!("sound hook: {e:?}"))?;
        // RL_AUDIO_LOG also logs each new kind of sound request, once (`FUN_0048aa79`: EAX = bank letter, EDX = type << 16 | class << 8).
        if std::env::var_os("RL_AUDIO_LOG").is_some() {
            let mut seen = std::collections::HashSet::new();
            uc.add_code_hook(SOUND_REQUEST as u64, SOUND_REQUEST as u64, move |uc, _, _| {
                let (bank, key) = (reg(uc, RegisterX86::EAX) as u8 as char, reg(uc, RegisterX86::EDX));
                if seen.insert((bank, key)) {
                    eprintln!(
                        "audio: new sound request bank {bank} type {} class {:#x} (key {key:#x})",
                        key >> 16,
                        key >> 8 & 0xff
                    );
                }
            })
            .map_err(|e| format!("sound hook: {e:?}"))?;
        }
        // F05 (docs/FIXES.md): the saved-game loader has just read the wave table (`call 0x458461` at 0x47b8ac): rebuild it from the INI.
        uc.add_code_hook(0x47b8b1, 0x47b8b1, |uc, _, _| rebuild_wave_table(uc))
            .map_err(|e| format!("wave hook: {e:?}"))?;
        // RL_TRACE=<hex addr>[,<hex addr>...] logs the registers each time the guest reaches an address.
        if let Ok(spec) = std::env::var("RL_TRACE") {
            for a in spec.split(',').filter_map(|v| u32::from_str_radix(v.trim().trim_start_matches("0x"), 16).ok()) {
                uc.add_code_hook(a as u64, a as u64, move |uc, addr, _| {
                    let r = |x| reg(uc, x);
                    eprintln!(
                        "[trace] {addr:#x} eax={:#x} ebx={:#x} ecx={:#x} edx={:#x} esi={:#x} edi={:#x} esp={:#x}",
                        r(RegisterX86::EAX),
                        r(RegisterX86::EBX),
                        r(RegisterX86::ECX),
                        r(RegisterX86::EDX),
                        r(RegisterX86::ESI),
                        r(RegisterX86::EDI),
                        r(RegisterX86::ESP)
                    );
                })
                .map_err(|e| format!("trace: {e:?}"))?;
            }
        }
        // RL_WATCH=<hex addr>[:<len>] logs guest writes to that range (debugging aid).
        if let Ok(spec) = std::env::var("RL_WATCH") {
            let (a, l) = spec.split_once(':').unwrap_or((&spec, "4"));
            if let (Ok(w), Ok(len)) = (u32::from_str_radix(a.trim_start_matches("0x"), 16), l.parse::<u32>()) {
                // RL_WATCH_MOD=<stride>:<offset> (decimal) only logs writes at that field of each stride-sized record.
                let modf: Option<(u64, u64)> = std::env::var("RL_WATCH_MOD")
                    .ok()
                    .and_then(|m| m.split_once(':').and_then(|(a, b)| Some((a.parse().ok()?, b.parse().ok()?))));
                uc.add_mem_hook(
                    HookType::MEM_WRITE,
                    w as u64,
                    (w + len.max(1) - 1) as u64,
                    move |uc, _, addr, size, val| {
                        if modf.is_some_and(|(st, off)| (addr - w as u64) % st != off) {
                            return true;
                        }
                        let esp = reg(uc, RegisterX86::ESP);
                        let stack: Vec<String> = (0..64)
                            .map(|i| rd32(uc, esp + i * 4))
                            .filter(|v| (0x401000..0x494000).contains(v))
                            .take(6)
                            .map(|v| format!("{v:#x}"))
                            .collect();
                        eprintln!(
                            "[watch] write {size} at {addr:#x} = {val:#x} from eip={:#x} stack: {}",
                            reg(uc, RegisterX86::EIP),
                            stack.join(" ")
                        );
                        true
                    },
                )
                .map_err(|e| format!("watch: {e:?}"))?;
            }
        }
        // Ported functions, before the first `emu_start` (after the patches, so a patched
        // function fails its guard and keeps running the patched guest code).
        crate::native::install(&mut uc, natives, crate::native::log_from_env()).map_err(|e| format!("native: {e}"))?;
        let config = crate::lockstep::Config::from_env()?;
        // A lockstep run stays off the network, so that it depends on nothing but its recording;
        // `RL_MP_NET` (the two-copy harness, `rl-tool mp-pair`) keeps it on.
        if config.is_none() || std::env::var_os("RL_MP_NET").is_some() {
            let net = crate::net::Net::new();
            net.set_identity(crate::net::Identity {
                build: crate::netsync::build_id(),
                rules: format!("{:?}", uc.get_data().rules.profile).to_ascii_lowercase(),
                content: crate::netsync::content_hash(&uc.get_data().vfs, &bytes),
            });
            let s = uc.get_data_mut();
            s.com.dplay = rl_host::dplay::Objects::new(net);
            s.netsync.enabled = true;
            s.netsync.config = crate::netsync::Config::from_env();
            s.netsync.image = crate::lockstep::writable_sections(&bytes);
        }
        uc.get_data_mut().mp_trace = crate::mp::Trace::from_env()?.map(Box::new);
        if let Some(cfg) = config {
            let ls = crate::lockstep::Lockstep::new(&cfg, crate::lockstep::writable_sections(&bytes))?;
            uc.get_data_mut().lockstep = Some(Box::new(ls));
        }
        if let Some(path) = std::env::var_os("RL_COVERAGE") {
            crate::coverage::install(&mut uc, path.into()).map_err(|e| format!("coverage: {e}"))?;
        }
        if let Some(path) = std::env::var_os("RL_STUBS") {
            uc.get_data_mut().stub_census = Some(Box::new(crate::stubs::Census::new(path.into())));
        }
        if let Some(cfg) = crate::capture::Config::from_env()? {
            for a in crate::capture::install(&mut uc, cfg)? {
                eprintln!("[capture] skipped {a:#x}: a native port runs there (use RL_NATIVE=none)");
            }
        }
        Ok(Machine { task: None, spare_stack: None, uc, pc: img.entry })
    }

    /// Runs the guest for up to `slice_us` microseconds of host time (0: until the guest yields).
    /// Returns `Some(exit code)` once the guest has exited.
    ///
    /// The game always runs with 0. A Unicorn timeout can stop the CPU between a code hook and
    /// the instruction it precedes, or skip a hook altogether (`docs/HYBRID.md` §2), so a
    /// machine with native replacement hooks refuses time slices. Once a nested guest call has
    /// failed (`State::nested_failure`), every call returns an error.
    pub fn step(&mut self, slice_us: u64) -> Result<Option<u32>, Box<dyn Error>> {
        if slice_us != 0 && self.uc.get_data().native_hooks {
            return Err("time slices are not supported with native hooks; use step(0)".into());
        }
        if let Some(f) = &self.uc.get_data().nested_failure {
            return Err(format!("nested guest call failed: {f}").into());
        }
        crate::lockstep::before_step(&mut self.uc);
        let mut pc = self.pc;
        let r = loop {
            // A resumable port, suspended in an earlier step or just met, runs first.
            if let Some(mut task) = self.task.take() {
                if !task.resume(&mut self.uc, pc) {
                    self.task = Some(task);
                    break Ok(());
                }
                self.spare_stack = task.into_stack();
                pc = reg(&self.uc, RegisterX86::EIP);
            }
            let r = self.uc.emu_start(pc as u64, 0, slice_us, 0);
            // A port's entry hook stopped the CPU: run it and carry on within the same step.
            if r.is_ok()
                && let Some(p) = self.uc.get_data_mut().pending_port.take_if(|p| p.resumable)
            {
                self.task = Some(crate::resume::Task::new(p, self.spare_stack.take()));
                continue;
            }
            if r.is_ok() && crate::native::run_pending_port(&mut self.uc) {
                pc = reg(&self.uc, RegisterX86::EIP);
                continue;
            }
            // Capture stopped the CPU to add its memory hooks: carry on within the same step, so
            // that capture does not move the step boundaries replayed input is keyed by.
            if r.is_ok() && self.uc.get_data().pending.is_none() && crate::capture::take_restart(&mut self.uc) {
                pc = reg(&self.uc, RegisterX86::EIP);
                continue;
            }
            break r;
        };
        crate::capture::idle(&mut self.uc);
        crate::lockstep::after_step(&mut self.uc);
        // A failed nested call leaves a half-run callee (and maybe its pending action): never
        // act on it or resume it.
        if let Some(f) = &self.uc.get_data().nested_failure {
            return Err(format!("nested guest call failed: {f}").into());
        }
        if let Err(e) = r {
            let eip = reg(&self.uc, RegisterX86::EIP);
            let regs: Vec<String> = [
                ("eax", RegisterX86::EAX),
                ("ebx", RegisterX86::EBX),
                ("ecx", RegisterX86::ECX),
                ("edx", RegisterX86::EDX),
                ("esi", RegisterX86::ESI),
                ("edi", RegisterX86::EDI),
                ("ebp", RegisterX86::EBP),
                ("esp", RegisterX86::ESP),
            ]
            .iter()
            .map(|(n, r)| format!("{n}={:#x}", reg(&self.uc, *r)))
            .collect();
            let esp = reg(&self.uc, RegisterX86::ESP);
            let stack: Vec<String> = (0..24)
                .map(|i| rd32(&self.uc, esp + i * 4))
                .filter(|v| (0x401000..0x494000).contains(v))
                .map(|v| format!("{v:#x}"))
                .collect();
            // RL_DUMP="4e3aec:16,5080a8:4" prints guest memory (hex) when the guest faults.
            if let Ok(spec) = std::env::var("RL_DUMP") {
                for part in spec.split(',') {
                    let (a, l) = part.split_once(':').unwrap_or((part, "16"));
                    // A leading '*' follows the pointer stored at the address first.
                    let (deref, a) = a.strip_prefix('*').map_or((false, a), |r| (true, r));
                    if let (Ok(mut a), Ok(l)) =
                        (u32::from_str_radix(a.trim_start_matches("0x"), 16), l.parse::<usize>())
                    {
                        if deref {
                            a = rd32(&self.uc, a);
                        }
                        let mut b = vec![0u8; l];
                        let ok = self.uc.mem_read(a as u64, &mut b).is_ok();
                        eprintln!(
                            "  dump {a:#x}+{l}: {}{}",
                            if ok { "" } else { "(unreadable) " },
                            b.iter().map(|x| format!("{x:02x}")).collect::<Vec<_>>().join(" ")
                        );
                    }
                }
            }
            if std::env::var_os("RL_STACKDUMP").is_some() {
                for i in 0..48 {
                    eprintln!("  [esp+{:#x}] = {:#x}", i * 4, rd32(&self.uc, esp + i * 4));
                }
            }
            return Err(format!(
                "guest fault {e:?} at eip={eip:#x} {} | code addrs on stack: {}",
                regs.join(" "),
                stack.join(" ")
            )
            .into());
        }
        match self.uc.get_data_mut().pending.take() {
            Some(Action::Exit(code)) => {
                // What the shutdown left counts as a last frame, so that replays compare it.
                crate::lockstep::end_frame(&mut self.uc);
                return Ok(Some(code));
            }
            // `task` has the CPU next.
            Some(Action::Continue) => {}
            Some(Action::Resume { pc: p, set_eax }) => {
                if let Some(v) = set_eax {
                    set_reg(&mut self.uc, RegisterX86::EAX, v);
                }
                self.uc.get_data_mut().skip_once = Some(p);
                self.pc = p;
            }
            Some(Action::Call { target, args, resume, set_eax, rest, temps }) => {
                let mut esp = reg(&self.uc, RegisterX86::ESP);
                for a in args.iter().rev() {
                    esp -= 4;
                    wr32(&mut self.uc, esp, *a);
                }
                esp -= 4;
                wr32(&mut self.uc, esp, TRAMP);
                set_reg(&mut self.uc, RegisterX86::ESP, esp);
                self.uc.get_data_mut().frames.push(Frame { resume, set_eax, rest, temps });
                self.pc = target;
            }
            // Timed out or stopped without an action: continue where the guest is.
            None => {
                let eip = reg(&self.uc, RegisterX86::EIP);
                if self.uc.get_data().last_hooked == Some(eip) {
                    // Stopped between the hook and the stub's `ret`: don't run the handler twice.
                    self.uc.get_data_mut().skip_once = Some(eip);
                }
                self.pc = eip;
            }
        }
        Ok(None)
    }
}

fn on_stub(uc: &mut Uc, addr: u32) {
    if uc.get_data().skip_once == Some(addr) {
        uc.get_data_mut().skip_once = None;
        return;
    }
    if addr == TRAMP {
        let mut fr = uc.get_data_mut().frames.pop().expect("callback return without a frame");
        if !fr.rest.is_empty() {
            let (target, args) = fr.rest.remove(0);
            uc.get_data_mut().pending = Some(Action::Call {
                target,
                args,
                resume: fr.resume,
                set_eax: fr.set_eax,
                rest: fr.rest,
                temps: fr.temps,
            });
        } else {
            for t in fr.temps {
                uc.get_data_mut().free(t);
            }
            uc.get_data_mut().pending = Some(Action::Resume { pc: fr.resume, set_eax: fr.set_eax });
        }
        let _ = uc.emu_stop();
        return;
    }
    uc.get_data_mut().last_hooked = Some(addr);
    let esp = reg(uc, RegisterX86::ESP);
    let mut args = [0u32; 14];
    for (i, a) in args.iter_mut().enumerate() {
        let mut b = [0u8; 4];
        if uc.mem_read((esp + 4 + 4 * i as u32) as u64, &mut b).is_ok() {
            *a = u32::from_le_bytes(b);
        }
    }
    let idx = ((addr - STUB_BASE) / 16) as usize;
    if let Some(c) = uc.get_data_mut().capture.as_mut().filter(|c| c.recording()) {
        c.collect_host_writes();
    }
    if uc.get_data().stub_census.is_some() {
        let ret = rd32(uc, esp);
        let imported = addr >= STUB_BASE + 16 && idx >= 1 && idx - 1 < uc.get_data().stubs.len();
        let (kind, name) = if imported {
            let n = uc.get_data().stubs[idx - 1].name.clone();
            (crate::stubs::kind(None, &n), n)
        } else if let Some((iface, n)) = uc.get_data().com.method(addr) {
            (crate::stubs::kind(Some(iface), n), format!("{iface}::{n}"))
        } else {
            ("win32", format!("unknown@{addr:#x}"))
        };
        if let Some(c) = uc.get_data_mut().stub_census.as_mut() {
            c.count(kind, &name, ret);
        }
    }
    let eax = if addr >= STUB_BASE + 16 && idx >= 1 && idx - 1 < uc.get_data().stubs.len() {
        match crate::synthetic::answer(uc, idx - 1, &args) {
            None => win32::call_import(uc, idx - 1, addr, &args),
            eax => eax,
        }
    } else {
        com::call_method(uc, addr, &args)
    };
    let wrote = uc.get_data_mut().capture.as_mut().map(|c| c.host_writes()).unwrap_or_default();
    if let Some(v) = eax {
        set_reg(uc, RegisterX86::EAX, v);
    }
    if uc.get_data().capture.as_ref().is_some_and(|c| c.recording()) {
        let name = match idx.checked_sub(1).and_then(|i| uc.get_data().stubs.get(i)) {
            Some(s) if addr >= STUB_BASE + 16 => s.name.clone(),
            _ => format!("com@{addr:#x}"),
        };
        // The callbacks of an enumeration, whose records are in `temps`.
        let callbacks = match &uc.get_data().pending {
            Some(Action::Call { target, args, rest, temps, .. }) if !temps.is_empty() => {
                [vec![(*target, args.clone())], rest.clone()].concat()
            }
            _ => Vec::new(),
        };
        let mut sent = Vec::new();
        if matches!(name.as_str(), "WriteFile" | "WriteConsoleA") {
            sent = rd_bytes(uc, args[1], args[2] as usize);
            crate::capture::host_read(uc, args[1], sent.len());
        }
        if let Some(c) = uc.get_data_mut().capture.as_mut() {
            c.host_call(&name, &args[..4], eax, wrote, &sent);
            for (target, args) in callbacks {
                c.host_call(&format!("{}{target:#x}", rl_game::difftest::CALLBACK), &args, None, Vec::new(), &[]);
            }
        }
    }
}

pub fn stop_with(uc: &mut Uc, a: Action) {
    uc.get_data_mut().pending = Some(a);
    let _ = uc.emu_stop();
}

#[allow(dead_code)]
pub fn err_name(e: uc_error) -> String {
    format!("{e:?}")
}

#[cfg(any(test, feature = "testing"))]
pub mod testing {
    use super::*;

    /// A machine running a tiny generated executable (see [`crate::pe::testing::exe`]).
    pub fn machine(code: &[u8], imports: &[&str]) -> Machine {
        machine_with(code, imports, &rl_game::port::Selection::all())
    }

    /// As [`machine`], with the ported functions in `natives` (whose guards match) hooked.
    pub fn machine_with(code: &[u8], imports: &[&str], natives: &rl_game::port::Selection) -> Machine {
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "rl-machine-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("TEST.EXE");
        std::fs::write(&exe, crate::pe::testing::exe(code, imports)).unwrap();
        Machine::with_natives(&exe, &dir, &dir, &dir, natives).unwrap()
    }

    /// Runs until the guest exits, with a bound on the number of time slices.
    pub fn run_to_exit(m: &mut Machine) -> Result<u32, String> {
        for _ in 0..1000 {
            match m.step(200_000) {
                Ok(Some(code)) => return Ok(code),
                Ok(None) => {}
                Err(e) => return Err(e.to_string()),
            }
        }
        Err("did not exit".into())
    }

    /// A bare guest: 2 MiB at the PE base (code/data), a stack, and a user dir that does not exist.
    pub fn bare_uc() -> Uc<'static> {
        let dir = std::env::temp_dir().join("rl-emu-bare");
        uc_in(&dir, &dir, &dir)
    }

    /// Like `bare_uc`, with the guest's `C:` (install), `D:` (disc) and per-user overlay on real directories.
    pub fn uc_in(install: &Path, disc: &Path, user: &Path) -> Uc<'static> {
        let mut uc = Unicorn::new_with_data(Arch::X86, Mode::MODE_32, State::new(install, disc, user)).unwrap();
        uc.mem_map(0x40_0000, 0x20_0000, Prot::ALL).unwrap();
        uc.mem_map((STACK_TOP - STACK_SIZE) as u64, STACK_SIZE as u64, Prot::ALL).unwrap();
        set_reg(&mut uc, RegisterX86::ESP, STACK_TOP - 0x1000);
        uc
    }

    /// `bare_uc` plus a guest heap and room for COM method stubs.
    pub fn com_uc() -> Uc<'static> {
        with_heap(bare_uc())
    }

    pub fn with_heap(mut uc: Uc<'static>) -> Uc<'static> {
        HostRam::map(&mut uc, HEAP_BASE, 0x80_0000).unwrap();
        HostRam::map(&mut uc, STUB_BASE, 0x1_0000).unwrap();
        uc.get_data_mut().com.table.next_stub = STUB_BASE + 0x100;
        uc
    }
}

#[cfg(test)]
mod tests {
    use super::testing::bare_uc;
    use super::*;

    fn state() -> State {
        let d = std::env::temp_dir();
        State::new(&d, &d, &d)
    }

    #[test]
    fn state_allocates_from_the_guest_heap() {
        // The allocator itself is tested in `rl_host::heap`.
        let mut s = state();
        let a = s.alloc(1);
        assert_eq!(a, HEAP_BASE);
        s.free(a);
        assert_eq!(s.heap.quarantine.len(), 1);
    }

    #[test]
    fn handles_increase_by_four() {
        let mut s = state();
        let (a, b) = (s.new_handle(), s.new_handle());
        assert_eq!(b, a + 4);
    }

    #[test]
    fn memory_helpers_round_trip() {
        let mut uc = bare_uc();
        wr32(&mut uc, 0x40_1000, 0xdead_beef);
        assert_eq!(rd32(&uc, 0x40_1000), 0xdead_beef);
        wr16(&mut uc, 0x40_1010, 0x1234);
        assert_eq!(rd_bytes(&uc, 0x40_1010, 2), [0x34, 0x12]);
        assert_eq!(wr_cstr(&mut uc, 0x40_1020, "Armaz\u{e9}m", 64), 7);
        assert_eq!(rd_bytes(&uc, 0x40_1020, 8), b"Armaz\xe9m\0");
        assert_eq!(rd_cstr(&uc, 0x40_1020), "Armaz\u{e9}m");
        assert_eq!(rd_cstr(&uc, 0), "");
        // Truncated to the buffer, still NUL-terminated.
        assert_eq!(wr_cstr(&mut uc, 0x40_1040, "abcdef", 4), 3);
        assert_eq!(rd_cstr(&uc, 0x40_1040), "abc");
        set_reg(&mut uc, RegisterX86::EBX, 77);
        assert_eq!(reg(&uc, RegisterX86::EBX), 77);
    }

    #[test]
    fn zeroed_alloc_clears_dirty_memory() {
        let mut uc = bare_uc();
        uc.mem_map(HEAP_BASE as u64, 0x10000, Prot::ALL).unwrap();
        wr_bytes(&mut uc, HEAP_BASE, &[0xaa; 64]);
        let a = zeroed_alloc(&mut uc, 40);
        assert_eq!(a, HEAP_BASE);
        assert_eq!(rd_bytes(&uc, a, 48), vec![0; 48]);
        assert_eq!(rd_bytes(&uc, a + 48, 1), [0xaa]);
    }

    #[test]
    fn building_accessor_patch_applies_only_to_the_original_bytes() {
        let mut uc = bare_uc();
        apply_patches(&mut uc);
        assert_eq!(rd_bytes(&uc, 0x41a4f4, 1), [0], "unknown code is left alone");
        wr_bytes(&mut uc, 0x41a4f4, &[0x52, 0x31, 0xd2, 0x66, 0x89, 0xc2, 0x89, 0xd0]);
        apply_patches(&mut uc);
        assert_eq!(rd_bytes(&uc, 0x41a4f4, 3), [0x0f, 0xb7, 0xc0]);
    }

    #[test]
    fn action_queue_cap_patch_applies_only_to_the_original_bytes() {
        let mut uc = bare_uc();
        patch_action_queue_cap(&mut uc);
        assert_eq!(rd_bytes(&uc, 0x47aad4, 1), [0], "unknown code is left alone");
        wr_bytes(&mut uc, 0x47aad2, &[0x83, 0xff, 0x32]);
        wr_bytes(&mut uc, 0x47ab1a, &[0x83, 0x3d, 0x80, 0xae, 0x50, 0x00, 0x32]);
        patch_action_queue_cap(&mut uc);
        assert_eq!(rd_bytes(&uc, 0x47aad2, 3), [0x83, 0xff, 16]);
        assert_eq!(rd_bytes(&uc, 0x47ab20, 1), [16]);
    }

    #[test]
    fn silent_tech_theft_patch_needs_the_original_bytes_and_free_padding() {
        let mut uc = bare_uc();
        wr_bytes(&mut uc, 0x4562f3, &[0x66, 0x39, 0xc6, 0x73, 0x2c]);
        wr_bytes(&mut uc, 0x493a40 + 47, &[1]);
        patch_silent_tech_theft(&mut uc);
        assert_eq!(rd_bytes(&uc, 0x4562f3, 1), [0x66], "the padding is in use: left alone");
        wr_bytes(&mut uc, 0x493a40 + 47, &[0]);
        patch_silent_tech_theft(&mut uc);
        let jmp = rd_bytes(&uc, 0x4562f3, 5);
        assert_eq!(jmp[0], 0xe9);
        let target = (0x4562f3u32 + 5).wrapping_add(u32::from_le_bytes(jmp[1..5].try_into().unwrap()));
        assert_eq!(target, 0x493a40, "the site jumps to the stub");
        assert_eq!(rd_bytes(&uc, 0x493a40, 5), [0x66, 0x39, 0xc6, 0x72, 0x20], "the stub redoes the compare");
        // The stub ends with the jump past the theft (message shown) and the one back to the success path.
        let jump_end = |end: u32| end.wrapping_add(u32::from_le_bytes(rd_bytes(&uc, end - 4, 4).try_into().unwrap()));
        assert_eq!(jump_end(0x493a40 + 37), 0x456324);
        assert_eq!(jump_end(0x493a40 + 42), 0x4562f8);
    }

    #[test]
    fn wave_table_is_rebuilt_from_monstre_ini() {
        let dir = std::env::temp_dir().join(format!("rl-waves-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("MONSTRE.INI"), "[GENERAL]\nGROUPE00 = 1, 2,1\nGROUPE03=2\nGROUPE04=x,1\n").unwrap();
        let mut uc = testing::uc_in(&dir, &dir, &dir);
        wr_bytes(&mut uc, 0x498400, &[0, 3, 30]); // group value 1 is unit type 3; 2 is out of range
        wr_bytes(&mut uc, 0x50af84, &[0xee; 16 * 26]);
        wr_bytes(&mut uc, 0x50b124, &[0xee; 16]);
        rebuild_wave_table(&mut uc);
        let table = rd_bytes(&uc, 0x50af84, 16 * 26);
        let mut want = vec![0u8; 16 * 26];
        want[3] = 2;
        want[4 * 26 + 3] = 1;
        assert_eq!(table, want);
        let mut sizes = [0u8; 16];
        sizes[0] = 2;
        sizes[4] = 1;
        assert_eq!(rd_bytes(&uc, 0x50b124, 16), sizes);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn err_name_is_debug_text() {
        assert_eq!(err_name(uc_error::NOMEM), format!("{:?}", uc_error::NOMEM));
    }
}

#[cfg(test)]
mod machine_tests {
    use super::testing::{machine, run_to_exit};
    use super::*;
    use crate::pe::testing::slot;

    fn call_slot(i: usize) -> Vec<u8> {
        let mut c = vec![0xff, 0x15];
        c.extend_from_slice(&slot(i).to_le_bytes());
        c
    }

    fn push(v: u32) -> Vec<u8> {
        let mut c = vec![0x68];
        c.extend_from_slice(&v.to_le_bytes());
        c
    }

    fn store_eax(addr: u32) -> Vec<u8> {
        let mut c = vec![0xa3];
        c.extend_from_slice(&addr.to_le_bytes());
        c
    }

    #[test]
    fn exit_code_comes_from_exit_process() {
        let code = [push(7), call_slot(0)].concat();
        let mut m = machine(&code, &["ExitProcess"]);
        assert_eq!(run_to_exit(&mut m), Ok(7));
    }

    #[test]
    fn imports_get_stubs_and_return_values_reach_eax() {
        // GetVersion -> [0x403000]; GetCurrentProcessId -> [0x403004]; ExitProcess(0).
        let code =
            [call_slot(0), store_eax(0x40_3000), call_slot(1), store_eax(0x40_3004), push(0), call_slot(2)].concat();
        let mut m = machine(&code, &["GetVersion", "GetCurrentProcessId", "ExitProcess"]);
        assert_eq!(run_to_exit(&mut m), Ok(0));
        assert_eq!(rd32(&m.uc, 0x40_3000), 0xc000_0a04);
        assert_eq!(rd32(&m.uc, 0x40_3004), 100);
        assert_eq!(m.uc.get_data().stubs.len(), 3);
        assert_eq!(m.uc.get_data().api_counts["GetVersion"], 1);
        assert_eq!(rd32(&m.uc, slot(0)), STUB_BASE + 16);
    }

    #[test]
    fn host_can_call_back_into_the_guest_and_resume() {
        // DirectPlayEnumerate(cb, ctx): the host calls cb(guid, name, 6, 0, ctx) in the guest and then returns.
        // cb stores ctx at [0x403004] and returns (stdcall, 5 args).
        let cb = [vec![0x8b, 0x44, 0x24, 0x14], store_eax(0x40_3004), vec![0x31, 0xc0, 0xc2, 0x14, 0x00]].concat();
        let main = [push(0x55), push(0x40_1100), call_slot(0), store_eax(0x40_3008), push(0), call_slot(1)].concat();
        let mut code = main;
        code.resize(0x100, 0x90);
        code.extend(cb);
        let mut m = machine(&code, &["#2", "ExitProcess"]);
        assert_eq!(run_to_exit(&mut m), Ok(0));
        assert_eq!(rd32(&m.uc, 0x40_3004), 0x55, "the callback ran with its context argument");
        assert_eq!(rd32(&m.uc, 0x40_3008), 0, "DP_OK is returned to the caller afterwards");
        assert!(m.uc.get_data().frames.is_empty());
    }

    #[test]
    fn busy_guest_is_time_sliced_and_faults_are_reported() {
        let mut m = machine(&[0xeb, 0xfe], &[]); // jmp $
        for _ in 0..3 {
            assert_eq!(m.step(2_000).unwrap(), None);
        }
        let mut m = machine(&[0xa1, 0x78, 0x56, 0x34, 0x12], &[]); // mov eax, [0x12345678]
        let e = run_to_exit(&mut m).unwrap_err();
        assert!(e.starts_with("guest fault"), "{e}");
        assert!(e.contains("READ_UNMAPPED") && e.contains("eip=0x4010"), "{e}");
    }

    #[test]
    fn missing_or_invalid_executables_are_errors() {
        let dir = std::env::temp_dir();
        assert!(Machine::new(&dir.join("no-such.exe"), &dir, &dir, &dir).is_err());
        let bad = dir.join(format!("rl-bad-{}.exe", std::process::id()));
        std::fs::write(&bad, b"not an exe").unwrap();
        assert!(Machine::new(&bad, &dir, &dir, &dir).is_err());
        let _ = std::fs::remove_file(bad);
    }
}
