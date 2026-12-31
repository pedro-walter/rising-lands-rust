//! The host side of the machine (P5-04): the host's state ([`Core`]) and the guest memory it owns
//! ([`HostRam`]). The message pump and clock (`win32.rs`), lockstep replay and the frame hashes
//! (`lockstep.rs`), input, network sync and the multiplayer trace work on a [`Core`].

use crate::recording::state::Cpu;
use crate::{com, vfs::Vfs};
use rl_game::bridge::{Bridge, Ref, reference};
use rl_game::campaign_menu;
use rl_game::input::group_press::GroupPress;
use rl_game::layout::SCREEN_ID;
use rl_game::rules::Rules;
use rl_game::skirmish;
use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    time::Instant,
};

pub const STUB_BASE: u32 = 0x7f00_0000;
pub const STUB_SIZE: u32 = 0x10000;
/// The `ret` at the start of the stubs, which the original's memory held; the import slots point at
/// the stubs after it.
pub const TRAMP: u32 = STUB_BASE;
pub use rl_host::heap::{HEAP_BASE, HEAP_SIZE};

pub struct Msg {
    pub hwnd: u32,
    pub message: u32,
    pub wparam: u32,
    pub lparam: u32,
}

pub use rl_host::win32::Window;

pub fn rd32(m: &(impl AsCore + ?Sized), addr: u32) -> u32 {
    let mut b = [0u8; 4];
    if !m.core().read(addr, &mut b) {
        panic!("read32 {addr:#x}: unmapped");
    }
    u32::from_le_bytes(b)
}

pub fn wr32(m: &mut (impl AsCore + ?Sized), addr: u32, v: u32) {
    wr_bytes(m, addr, &v.to_le_bytes());
}

pub fn rd_bytes(m: &(impl AsCore + ?Sized), addr: u32, n: usize) -> Vec<u8> {
    let mut b = vec![0u8; n];
    if !m.core().read(addr, &mut b) {
        panic!("read {addr:#x}+{n}: unmapped");
    }
    b
}

/// Writes guest memory; panics if it is not all mapped.
pub fn wr_bytes(m: &mut (impl AsCore + ?Sized), addr: u32, b: &[u8]) {
    if !m.core_mut().write(addr, b) {
        panic!("write {addr:#x}+{}: unmapped", b.len());
    }
}

pub fn rd_cstr(m: &(impl AsCore + ?Sized), addr: u32) -> String {
    if addr == 0 {
        return String::new();
    }
    let c = m.core();
    let mut out = Vec::new();
    let mut a = addr;
    loop {
        let mut b = [0u8; 1];
        if !c.read(a, &mut b) || b[0] == 0 || out.len() > 4096 {
            break;
        }
        out.push(b[0]);
        a += 1;
    }
    out.iter().map(|&c| c as char).collect()
}

/// The host's state: everything the host services, the pump, the clock and the replay keep,
/// and every byte of guest memory ([`Core::ram`]).
pub struct Core {
    pub heap: rl_host::heap::Heap,
    /// Rules profile handed to ported code (`docs/FIXES.md`).
    pub rules: Rules,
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
    pub ini: rl_host::ini::IniCache,
    /// Set when the guest yielded on an empty message pump (`PeekMessageA` / `GetMessageA`).
    pub yielded_idle: bool,
    /// Game-loop passes so far (empty message polls); scripts in a window count these.
    pub idle_frames: u64,
    /// Lockstep mode: virtual clock, recording, replay, state hashes ([`crate::lockstep`]).
    pub lockstep: Option<Box<crate::lockstep::Lockstep>>,
    /// Steps native code stood in for (`rl_host::Services::skipped_steps`): the lockstep counter
    /// adds them before its next step and drops them at the end of a frame
    /// ([`crate::lockstep::before_step`]).
    pub skipped_steps: u32,
    /// The two-copy multiplayer trace (`RL_MP_TRACE`, [`crate::mp`]).
    pub mp_trace: Option<Box<crate::mp::Trace>>,
    /// The digests by subsystem of every frame (`RL_DIGEST`, [`crate::digest`]).
    pub digest: Option<Box<crate::digest::Trace>>,
    /// A player plays, so the host features that move the view or draw on the map are on: the
    /// double press of a control group (P6-42) and the research progress in the laboratory's
    /// panel (P6-43), the button, key and marks of the rally points (P6-85), the production queues (P6-87). Off for recordings, replays and scripted runs, whose hashes they would
    /// change; the game's driver sets it.
    pub player_features: bool,
    /// How high the row of the production queue is in the picture (P6-87).
    pub queue_row: u16,
    /// A mission started or a saved game was loaded, since the host last looked (P6-44).
    pub began: Option<rl_game::port::Began>,
    /// The rules of the campaign being played and of its saved games (P6-59): the game goes over to them with its
    /// next load or mission. None in a run without a campaign.
    pub campaign_rules: Option<crate::rules_ahead::CampaignRules>,
    /// The host has screens for the campaigns, behind the one-player menu (P6-51, [`rl_game::campaign_menu`]).
    pub campaign_screens: bool,
    /// The entry of that menu the player chose, since the host last looked.
    pub campaign_chosen: Option<u8>,
    /// The digit presses of P6-42.
    pub group_press: GroupPress,
    /// Keeping network peers in step (MP-02, [`crate::netsync`]).
    pub netsync: crate::netsync::Netsync,
    /// Guest memory, all of it host-allocated ([`HostRam`]): the image, the stack, the heap, the stubs.
    pub ram: Vec<HostRam>,
    /// The state that structs own instead of guest memory ([`Core::with_memory`]).
    pub bridge: Bridge,
    /// What the host answers a game that is recorded or played back ([`crate::recording`]).
    pub tape: Option<Box<rl_host::tape::Tape>>,
    /// The recording or the playback of a player's game.
    pub session: Option<Box<crate::recording::Session>>,
    /// The exe's writable sections, `[start, end)`.
    pub image: Vec<(u32, u32)>,
    /// The game's program.
    pub exe: PathBuf,
}

impl Core {
    pub fn new(install: &Path, disc: &Path, userdir: &Path) -> Core {
        Core {
            heap: Default::default(),
            rules: Default::default(),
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
            ini: Default::default(),
            yielded_idle: false,
            idle_frames: 0,
            lockstep: None,
            skipped_steps: 0,
            mp_trace: None,
            digest: None,
            player_features: false,
            queue_row: 0,
            began: None,
            campaign_rules: None,
            campaign_screens: false,
            campaign_chosen: None,
            group_press: Default::default(),
            netsync: Default::default(),
            ram: Vec::new(),
            bridge: Bridge::default(),
            tape: None,
            session: None,
            image: Vec::new(),
            exe: install.join("RISING.EXE"),
        }
    }

    /// First-fit allocation from the guest heap (the memory may be dirty; see
    /// [`zeroed_alloc`]).
    pub fn alloc(&mut self, size: u32) -> u32 {
        self.heap.alloc(size)
    }

    pub fn free(&mut self, addr: u32) {
        self.heap.free(addr)
    }

    pub fn new_handle(&mut self) -> u32 {
        self.objects.new_handle()
    }

    /// The host services over this state.
    pub fn services(&mut self) -> rl_host::Services<'_> {
        let (files, sounds, frame_clock) = match self.tape.as_deref_mut() {
            Some(rl_host::tape::Tape { files, sounds, clock }) => (Some(files), Some(sounds), Some(clock)),
            None => (None, None, None),
        };
        let win32 = rl_host::win32::Imports {
            vfs: &mut self.vfs,
            last_error: &mut self.last_error,
            notices: &mut self.notices,
            ini: &mut self.ini,
            clock: Box::new(Clock { lockstep: &mut self.lockstep, tape: frame_clock, start: self.start }),
            win: &mut self.win,
            cd: &self.mixer,
            objects: &mut self.objects,
            cursor: &mut self.cursor,
            reported_cursor: &mut self.reported_cursor,
            block_edges: self.block_edges,
            tape: files,
        };
        let ram = GuestRam { ram: &mut self.ram };
        let guest = rl_host::com::Guest::new(&mut self.com.table, ram);
        let ddraw = rl_host::ddraw::Host { objects: &mut self.com.ddraw, guest: guest.clone() };
        let dsound = rl_host::dsound::Host {
            objects: &mut self.com.dsound,
            mixer: &self.mixer,
            guest: guest.clone(),
            tape: sounds,
        };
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

    /// Has the next tick of the one-player menu do what the player chose in the host's campaign screens. False if
    /// that menu is not on the screen.
    pub fn start_campaign(&mut self, start: campaign_menu::Start) -> bool {
        let there = self.in_campaign_menu();
        if there {
            self.bridge.state_mut().campaign = Some(start);
        }
        there
    }

    /// Has the game start a skirmish with its next tick, as the player chose it in the host's screen. False if the
    /// one-player menu is not on the screen.
    pub fn start_skirmish(&mut self, setup: skirmish::Setup) -> bool {
        let there = self.in_campaign_menu();
        if there {
            self.bridge.state_mut().skirmish = Some(setup);
            self.with_memory(|c| SCREEN_ID.set(c, 0));
        }
        there
    }

    /// Whether [`Core::start_campaign`] is still to be done.
    pub fn campaign_starts(&self) -> bool {
        self.bridge.state().campaign.is_some()
    }

    /// Whether the one-player menu is on the screen.
    pub fn in_campaign_menu(&mut self) -> bool {
        SCREEN_ID.get(self) == campaign_menu::SCREEN
    }

    /// Runs `f` with the whole state in guest memory, for whatever looks at the original's addresses
    /// from outside the ports: hashes, dumps, the debug console, the network. What `f` writes there
    /// counts. (`docs/BRIDGE.md`)
    pub fn with_memory<R>(&mut self, f: impl FnOnce(&mut Core) -> R) -> R {
        let exported = self.export_state();
        let r = f(self);
        if exported {
            self.import_state();
        }
        r
    }

    /// Puts the state that structs own into guest memory, which holds the truth from then on. False if
    /// it did already.
    pub fn export_state(&mut self) -> bool {
        let heap = &self.heap;
        self.bridge.export(&mut GuestRam { ram: &mut self.ram }, &|p| heap.block(p))
    }

    /// Gives the state back to its structs, as the ports need it. False if they had it already.
    pub fn import_state(&mut self) -> bool {
        let heap = &self.heap;
        self.bridge.import(&mut GuestRam { ram: &mut self.ram }, &|p| heap.block(p))
    }

    /// The address `p`, which may point into one of the moved fields `into`.
    pub fn reference(&self, p: u32, into: &[&'static str]) -> Ref {
        reference(self, &|p| self.heap.block(p), p, into)
    }

    /// The address that `r` stands for.
    pub fn address(&self, r: Ref) -> u32 {
        r.address(self, &|p| self.heap.block(p))
    }

    /// What structs have of the guest bytes `[addr, addr + len)`; empty if none of them is theirs now.
    pub fn owned_bytes(&self, addr: u32, len: usize) -> Vec<Option<u8>> {
        if !self.bridge.is_owned() {
            return Vec::new();
        }
        self.bridge.state().owned_bytes(self, &|p| self.heap.block(p), addr, len)
    }

    /// Where guest memory has what structs own, `[lo, hi)`, in address order.
    pub fn moved_places(&self) -> Vec<(u32, u32)> {
        self.bridge.places(self, &|p| self.heap.block(p))
    }

    /// The guest bytes `[lo, hi)` in place, if one block holds all of them.
    pub fn slice(&self, lo: u32, hi: u32) -> Option<&[u8]> {
        self.bridge.guard(lo, (hi - lo) as usize, "a read");
        self.ram.iter().find_map(|r| r.get(lo, hi))
    }

    /// Reads guest memory into `out`, across adjacent blocks. False if a byte is not mapped (what
    /// was read so far is in `out`).
    pub fn read(&self, addr: u32, out: &mut [u8]) -> bool {
        self.bridge.guard(addr, out.len(), "a read");
        let mut at = addr as u64;
        let mut done = 0;
        while done < out.len() {
            let Some(r) = self.ram.iter().find(|r| r.contains(at)) else { return false };
            let n = ((r.end() - at) as usize).min(out.len() - done);
            out[done..done + n].copy_from_slice(r.bytes(at as u32, n));
            done += n;
            at += n as u64;
        }
        true
    }

    /// Writes guest memory, across adjacent blocks. False if a byte is not mapped (nothing is
    /// written then).
    pub fn write(&mut self, addr: u32, data: &[u8]) -> bool {
        self.bridge.guard(addr, data.len(), "a write");
        let mut at = addr as u64;
        let end = at + data.len() as u64;
        while at < end {
            match self.ram.iter().find(|r| r.contains(at)) {
                Some(r) => at = r.end(),
                None => return false,
            }
        }
        let mut at = addr as u64;
        let mut done = 0;
        while done < data.len() {
            let r = self.ram.iter_mut().find(|r| r.contains(at)).expect("checked above");
            let n = ((r.end() - at) as usize).min(data.len() - done);
            r.bytes_mut(at as u32, n).copy_from_slice(&data[done..done + n]);
            done += n;
            at += n as u64;
        }
        true
    }
}

/// `rl_mem`'s per-byte policy over all of guest memory: unmapped bytes read 0, writes there are
/// dropped.
impl rl_mem::Mem for Core {
    fn rd_bytes(&self, addr: u32, out: &mut [u8]) {
        self.bridge.guard(addr, out.len(), "a read");
        GuestRam::read(&self.ram, addr, out);
    }

    fn wr_bytes(&mut self, addr: u32, data: &[u8]) {
        self.bridge.guard(addr, data.len(), "a write");
        GuestRam::write(&mut self.ram, addr, data);
    }
}

/// Anything that has a [`Core`]: the core itself and the machine around it.
pub trait AsCore {
    fn core(&self) -> &Core;
    fn core_mut(&mut self) -> &mut Core;
}

impl AsCore for Core {
    fn core(&self) -> &Core {
        self
    }

    fn core_mut(&mut self) -> &mut Core {
        self
    }
}

/// What the host side asks of the machine a [`Core`] is in: the core, and the debug console.
pub trait Backend: AsCore {
    /// Runs a debug console command (`crate::debug::run`); the text is what it answers.
    fn console(&mut self, line: &str) -> String;
}

/// The debug console's way into the game's code (`crate::debug`).
pub trait Console: AsCore {
    /// Calls the function at `target` with EAX, EDX, EBX, ECX = `regs` (ESI and EDI too, if given)
    /// and `stack` pushed below the stopped guest's stack pointer (less 0x100), and answers EAX.
    /// The registers and the x87 state are put back afterwards. A call that would yield to the
    /// host is cut short (an error).
    fn console_call(
        &mut self,
        target: u32,
        regs: [u32; 4],
        esi: Option<u32>,
        edi: Option<u32>,
        stack: &[u32],
    ) -> Result<u32, String>;
}

/// A whole machine as the game's driver (`rising-lands`) runs it, one step at a time.
pub trait Driver: Backend {
    /// Runs the game to its next stop: a poll of the message queue (an empty one ends the frame) or
    /// the exit, whose code it answers. An error is fatal.
    fn step(&mut self) -> Result<Option<u32>, Box<dyn std::error::Error>>;
    /// The registers where the game stopped, and the x87 state.
    fn cpu(&self) -> Cpu;
    fn set_cpu(&mut self, cpu: Cpu);
}

/// Where the debug console's calls return to: inside the PE header, never executed.
pub const CALL_TRAP: u32 = 0x40_0010;

impl Core {
    /// Guest memory as the original's process has it, in [`Core::ram`]: the image (`img`, every
    /// section as loaded), the zero pages up to [`rl_mem::IMAGE_END`] (F03), the stack, the heap and
    /// the import stubs, one `ret N` per import (its address in the import's slot). Answers the
    /// imports' names, in stub order.
    pub fn map_guest(&mut self, img: &rl_mem::pe::Image) -> Result<Vec<String>, String> {
        use rl_mem::{IMAGE_END, STACK_SIZE, STACK_TOP};
        self.ram.push(HostRam::new(img.base, (img.size + 0xfff) & !0xfff)?);
        for (a, d) in &img.chunks {
            assert!(self.write(*a, d), "section at {a:#x} outside the image");
        }
        // F03 (docs/FIXES.md): the building table (0x49a0c8, stride 0x114) is indexed by 16-bit ids that may be 0xffff
        // ("none") with no range check in dozens of accessors; zeroed pages up to the end of what
        // such an index can reach turn those reads into harmless zeros instead of a fault.
        let tail = (img.base + img.size + 0xfff) & !0xfff;
        for (base, len) in [(tail, IMAGE_END - tail), (STACK_TOP - STACK_SIZE, STACK_SIZE), (HEAP_BASE, HEAP_SIZE)] {
            self.ram.push(HostRam::new(base, len)?);
        }
        self.ram.push(HostRam::new(STUB_BASE, STUB_SIZE)?);
        self.write(TRAMP, &[0xc3]);
        // One stub per import; `ret N` pops the stdcall arguments.
        let mut next = STUB_BASE + 16;
        let mut names = Vec::new();
        for imp in &img.imports {
            let (bytes, cdecl) = crate::win32::arg_bytes(&imp.dll, &imp.name);
            let code: Vec<u8> = if cdecl { vec![0xc3] } else { vec![0xc2, bytes as u8, (bytes >> 8) as u8] };
            self.write(next, &code);
            self.write(imp.slot, &next.to_le_bytes());
            names.push(imp.name.clone());
            next += 16;
        }
        self.com.table.next_stub = next;
        Ok(names)
    }

    /// Whether the rules must stay as they are: others count on them, in a recording or a replay that runs and
    /// in a network session.
    pub fn fixed_rules(&self) -> bool {
        self.lockstep.as_ref().is_some_and(|l| l.keeps_rules() && l.started()) || crate::netsync::in_session(self)
    }

    /// Changes the rules after [`Core::configure`]: before the game runs (P6-40: the player's saved choice, or the
    /// answer to the first launch's question), or at a load or the start of a mission (P6-59,
    /// [`rl_game::rules_change`]). Ported code asks for them afresh each time, so any moment between two of its calls
    /// will do; what a game under way needs repaired is the caller's to know. Refused, and nothing
    /// changed, where [`Core::fixed_rules`].
    pub fn set_rules(&mut self, rules: Rules) -> Result<(), String> {
        if rules != self.rules && self.fixed_rules() {
            return Err("the rules cannot change in a recording, a replay or a network session".into());
        }
        if let Some(ls) = self.lockstep.as_mut() {
            ls.set_rules(rules)?;
        }
        self.rules = rules;
        if self.netsync.enabled {
            self.com.dplay.net.set_identity_rules(rules.name());
        }
        Ok(())
    }

    /// Takes the player's mods from `folder` (`RL_MODS`; empty: no mods), else from the user
    /// directory's, and says so in the log.
    fn load_mods(&mut self, folder: Option<PathBuf>) {
        let named = folder.is_some();
        let dir = folder.unwrap_or_else(|| self.vfs.overlay.join(rl_host::mods::FOLDER));
        if dir.as_os_str().is_empty() || !named && !dir.exists() {
            return;
        }
        for line in self.vfs.load_mods(&dir) {
            eprintln!("mods: {line}");
        }
    }

    /// The host's set-up from the environment, for the executable `exe`: the rules profile
    /// (`RL_RULES`, [`rules_from_env`]), the network (off in a
    /// lockstep run unless `RL_MP_NET`), network sync, the multiplayer trace and the lockstep session.
    pub fn configure(&mut self, exe: &[u8]) -> Result<(), Box<dyn std::error::Error>> {
        let config = crate::lockstep::Config::from_env()?;
        self.image = crate::lockstep::writable_sections(exe);
        self.bridge.check = std::env::var_os("RL_BRIDGE_CHECK").is_some_and(|v| v == "1");
        self.rules = rules_from_env()?;
        if self.rules != Default::default() {
            eprintln!("rules profile: {} (RL_RULES)", self.rules.name());
        }
        // The player's mods (F29), before anything reads a game file. A recording or a replay is of the
        // game as it was installed; the two-copy harness runs in lockstep mode but plays for real.
        let two_copies = std::env::var_os("RL_MP_NET").is_some();
        if config.as_ref().is_none_or(|c| two_copies && c.record.is_none() && c.replay.is_none()) {
            self.load_mods(std::env::var_os("RL_MODS").map(Into::into));
        }
        // A lockstep run stays off the network, so that it depends on nothing but its recording;
        // `RL_MP_NET` (the two-copy harness, `rl-tool mp-pair`) keeps it on.
        if config.is_none() || two_copies {
            let net = crate::net::Net::new();
            net.set_identity(crate::net::Identity {
                build: crate::netsync::build_id(),
                rules: self.rules.name().into(),
                content: crate::netsync::content_hash(&self.vfs, exe),
            });
            self.com.dplay = rl_host::dplay::Objects::new(net);
            self.netsync.enabled = true;
            self.netsync.config = crate::netsync::Config::from_env();
            self.netsync.image = crate::lockstep::writable_sections(exe);
        }
        self.mp_trace = crate::mp::Trace::from_env()?.map(Box::new);
        self.digest = crate::digest::Trace::from_env()?.map(Box::new);
        if let Some(cfg) = config {
            let mut ls = crate::lockstep::Lockstep::new(&cfg, crate::lockstep::writable_sections(exe))?;
            ls.set_rules(self.rules)?;
            self.lockstep = Some(Box::new(ls));
        }
        Ok(())
    }
}

/// The rules `RL_RULES` asks for (`docs/FIXES.md`): `original`, also when it is not set, `fixed`, or
/// `fixed-no-c40` (`fixed` with the monster waves as in the original).
fn rules_from_env() -> Result<Rules, String> {
    match std::env::var_os("RL_RULES") {
        None => Ok(Rules::default()),
        Some(v) => parse_rules(&v.to_string_lossy()),
    }
}

fn parse_rules(v: &str) -> Result<Rules, String> {
    Rules::parse(v)
        .ok_or_else(|| format!("RL_RULES: unknown rules profile `{v}` (use `original`, `fixed` or `fixed-no-c40`)"))
}

/// `timeGetTime` / `GetTickCount`: the lockstep clock when a lockstep session runs, else the
/// milliseconds since the machine started, which a player's recording holds for a frame.
struct Clock<'a> {
    lockstep: &'a mut Option<Box<crate::lockstep::Lockstep>>,
    tape: Option<&'a mut rl_host::tape::FrameClock>,
    start: Instant,
}

impl rl_host::win32::Clock for Clock<'_> {
    fn now_ms(&mut self) -> u32 {
        match (self.lockstep.as_mut(), self.tape.as_mut()) {
            (Some(ls), _) => ls.tick(),
            (None, Some(t)) => t.ask(),
            (None, None) => self.start.elapsed().as_millis() as u32,
        }
    }
}

/// Guest memory: all of it is allocated by the host (`Core::ram`), zeroed, so that the host reads
/// and writes it in place and the state hash needs no copy.
pub struct HostRam {
    base: u32,
    ptr: std::ptr::NonNull<u8>,
    layout: std::alloc::Layout,
}

// SAFETY: plain memory, owned by this block alone.
unsafe impl Send for HostRam {}

impl HostRam {
    /// `len` zeroed bytes for `[base, base + len)`.
    pub fn new(base: u32, len: u32) -> Result<HostRam, String> {
        if len == 0 {
            return Err(format!("map {base:#x}: empty"));
        }
        // Not aligned to pages: for that the allocator would write all of the zeros itself, and half a gigabyte of heap
        // that the game never uses would be real memory.
        let layout = std::alloc::Layout::from_size_align(len as usize, 16).map_err(|e| e.to_string())?;
        // SAFETY: `len` is non-zero.
        let ptr = std::ptr::NonNull::new(unsafe { std::alloc::alloc_zeroed(layout) })
            .ok_or_else(|| format!("out of memory for {len:#x} bytes at {base:#x}"))?;
        Ok(HostRam { base, ptr, layout })
    }

    pub fn base(&self) -> u32 {
        self.base
    }

    pub fn len(&self) -> u32 {
        self.layout.size() as u32
    }

    pub fn is_empty(&self) -> bool {
        self.layout.size() == 0
    }

    fn end(&self) -> u64 {
        self.base as u64 + self.layout.size() as u64
    }

    fn contains(&self, a: u64) -> bool {
        (self.base as u64..self.end()).contains(&a)
    }

    /// `n` bytes at `a`, which the caller has checked are inside.
    fn bytes(&self, a: u32, n: usize) -> &[u8] {
        // SAFETY: inside the allocation (checked by the caller).
        unsafe { std::slice::from_raw_parts(self.ptr.as_ptr().add((a - self.base) as usize), n) }
    }

    fn bytes_mut(&mut self, a: u32, n: usize) -> &mut [u8] {
        // SAFETY: as in `bytes`, and `&mut self` keeps every other host reference away.
        unsafe { std::slice::from_raw_parts_mut(self.ptr.as_ptr().add((a - self.base) as usize), n) }
    }

    /// The guest bytes `[lo, hi)`, if this block holds all of them.
    pub fn get(&self, lo: u32, hi: u32) -> Option<&[u8]> {
        if lo < self.base || lo > hi || hi as u64 > self.end() {
            return None;
        }
        Some(self.bytes(lo, (hi - lo) as usize))
    }

    /// [`HostRam::get`], writable.
    fn get_mut(&mut self, lo: u32, hi: u32) -> Option<&mut [u8]> {
        self.get(lo, hi)?;
        Some(self.bytes_mut(lo, (hi - lo) as usize))
    }
}

impl Drop for HostRam {
    fn drop(&mut self) {
        // SAFETY: allocated in `new` with this layout.
        unsafe { std::alloc::dealloc(self.ptr.as_ptr(), self.layout) }
    }
}

/// The [`HostRam`] blocks as guest memory, for host services that work on the guest's memory (the
/// DirectDraw surfaces, the sound buffers) while the rest of [`Core`] is borrowed too. Only for
/// data: an access must
/// lie in one block: what is not (nothing the services touch) reads 0 and is not written.
pub struct GuestRam<'a> {
    pub ram: &'a mut [HostRam],
}

impl GuestRam<'_> {
    fn read(ram: &[HostRam], addr: u32, out: &mut [u8]) {
        let hi = addr.wrapping_add(out.len() as u32);
        match ram.iter().find_map(|r| r.get(addr, hi)) {
            Some(b) => out.copy_from_slice(b),
            None => out.fill(0),
        }
    }

    fn write(ram: &mut [HostRam], addr: u32, data: &[u8]) {
        let hi = addr.wrapping_add(data.len() as u32);
        if let Some(b) = ram.iter_mut().find_map(|r| r.get_mut(addr, hi)) {
            b.copy_from_slice(data);
        }
    }
}

impl rl_mem::Mem for GuestRam<'_> {
    fn rd_bytes(&self, addr: u32, out: &mut [u8]) {
        GuestRam::read(self.ram, addr, out);
    }

    fn wr_bytes(&mut self, addr: u32, data: &[u8]) {
        GuestRam::write(self.ram, addr, data);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rl_game::rules::Profile;

    #[test]
    fn rl_rules_names_a_profile_and_nothing_else() {
        assert_eq!(parse_rules("original"), Ok(Rules::default()));
        assert_eq!(parse_rules("fixed"), Ok(Rules::from(Profile::Fixed)));
        assert_eq!(parse_rules("fixed-no-c40"), Ok(Rules::new(Profile::Fixed, false)));
        for v in ["", "Fixed", "fix"] {
            let e = parse_rules(v).unwrap_err();
            assert!(e.contains(&format!("`{v}`")) && e.contains("`original`, `fixed` or"), "{e}");
        }
    }

    fn core() -> Core {
        let d = std::env::temp_dir();
        Core::new(&d, &d, &d)
    }

    #[test]
    fn core_allocates_from_the_guest_heap() {
        // The allocator itself is tested in `rl_host::heap`.
        let mut c = core();
        let a = c.alloc(1);
        assert_eq!(a, HEAP_BASE);
        c.free(a);
        assert_eq!(c.heap.quarantine.len(), 1);
    }

    #[test]
    fn handles_increase_by_four() {
        let mut c = core();
        let (a, b) = (c.new_handle(), c.new_handle());
        assert_eq!(b, a + 4);
    }

    #[test]
    fn reads_and_writes_span_adjacent_blocks_and_fail_outside() {
        let mut c = core();
        c.ram.push(HostRam::new(0x1000, 0x1000).unwrap());
        c.ram.push(HostRam::new(0x2000, 0x1000).unwrap());
        assert!(c.write(0x1ffe, &[1, 2, 3, 4]));
        let mut b = [0u8; 4];
        assert!(c.read(0x1ffe, &mut b));
        assert_eq!(b, [1, 2, 3, 4]);
        assert_eq!(c.slice(0x1ffe, 0x2000), Some(&[1u8, 2][..]));
        assert_eq!(c.slice(0x1ffe, 0x2002), None, "not in one block");
        // A write that leaves the memory writes nothing.
        assert!(!c.write(0x2ffe, &[9, 9, 9, 9]));
        assert!(c.read(0x2ffe, &mut b[..2]));
        assert_eq!(b[..2], [0, 0]);
        assert!(!c.read(0x3000, &mut b));
        assert!(!c.read(0xfff, &mut b), "0x1000 is the first mapped byte");
        assert!(c.read(0x1000, &mut []));
    }

    #[test]
    fn mem_policy_reads_zero_outside_and_drops_writes() {
        use rl_mem::Mem;
        let mut c = core();
        c.ram.push(HostRam::new(0x1000, 0x1000).unwrap());
        let mut b = [0xffu8; 2];
        c.rd_bytes(0x0fff, &mut b);
        assert_eq!(b, [0, 0], "a range not in one block reads 0");
        c.wr_bytes(0x1010, &[7]);
        c.wr_bytes(0x5000, &[8]);
        c.rd_bytes(0x1010, &mut b[..1]);
        assert_eq!(b[0], 7);
        assert!(HostRam::new(0, 0).is_err());
    }
}
