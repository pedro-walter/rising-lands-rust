//! The whole state of a game that waits for its next frame ([`freeze`]), and a machine that takes it over ([`thaw`]).
//!
//! It is all in guest memory and in the [`Core`]: while the game waits in its main loop, its coroutine holds nothing but
//! what it had there from the start. Another place where it waits (a movie) has another stack pointer, and is refused.

use super::bytes::{In, Out};
use crate::core::{Core, Driver, HEAP_BASE, Msg};
use rl_game::bridge::{Apart, Bridge};
use rl_game::input::group_press::GroupPress;
use rl_game::layout::sound::{CD_TRACK, CD_TRACK_NUMBER};
use rl_game::port::{F80, Fpu, Regs};
use rl_game::savegame::extra::Extra;
use rl_game::skirmish::Game;
use rl_host::audio::{Kind, Voice};
use rl_host::com::{Table, TableState};
use rl_host::ddraw::{Obj, Surface};
use rl_host::dsound::Buffer;
use rl_host::win32::Window;
use std::path::Path;

const PAGE: usize = 0x1000;

/// The processor's part of the state.
#[derive(Clone, Copy, Debug)]
pub struct Cpu {
    pub regs: Regs,
    pub fpu: Fpu,
}

pub struct Frozen {
    /// The host's part.
    pub host: Vec<u8>,
    /// Guest memory: the address and the bytes of each piece. What is in none is 0.
    pub ram: Vec<(u32, Vec<u8>)>,
}

/// The state of `m`, whose clock says `now`. The game does not notice.
pub fn freeze(m: &mut dyn Driver, now: u32) -> Frozen {
    let cpu = m.cpu();
    let core = m.core_mut();
    let mut out = Out::default();
    host(core, cpu, now, &mut out);
    let ram = core.with_memory(|c| {
        let mut ram = Vec::new();
        for r in &c.ram {
            // Nothing was ever written above the heap's end.
            let end = if r.base() == HEAP_BASE { c.heap.next } else { r.base() + r.len() };
            let all = r.get(r.base(), end).expect("inside its own block");
            // The image and the stubs are not 0 in a fresh machine: a page of theirs that is must be told.
            pieces(r.base(), all, |_, page| r.base() < HEAP_BASE || page.iter().any(|&b| b != 0), &mut ram);
        }
        ram
    });
    Frozen { host: out.0, ram }
}

/// Adds the runs of pages of `all` that are `wanted` (by address and content) to `to`, none longer than 1 MB.
fn pieces(base: u32, all: &[u8], wanted: impl Fn(u32, &[u8]) -> bool, to: &mut Vec<(u32, Vec<u8>)>) {
    let mut open = false;
    for (i, page) in all.chunks(PAGE).enumerate() {
        let at = base + (i * PAGE) as u32;
        if !wanted(at, page) {
            open = false;
            continue;
        }
        match to.last_mut().filter(|p| open && p.1.len() < 1 << 20) {
            Some(p) => p.1.extend_from_slice(page),
            None => to.push((at, page.to_vec())),
        }
        open = true;
    }
}

/// A machine's memory before its first step.
pub struct Fresh(Core);

impl Fresh {
    pub fn new(exe: &[u8]) -> Result<Fresh, String> {
        let none = Path::new("");
        let mut core = Core::new(none, none, none);
        core.map_guest(&rl_mem::pe::load(exe).map_err(|e| e.to_string())?)?;
        Ok(Fresh(core))
    }

    /// The pages of `piece` that a fresh machine does not have: none of the exe's own bytes.
    pub fn changed(&self, piece: (u32, Vec<u8>)) -> Vec<(u32, Vec<u8>)> {
        let mut out = Vec::new();
        let same = |at: u32, page: &[u8]| self.0.slice(at, at + page.len() as u32) == Some(page);
        pieces(piece.0, &piece.1, |at, page| !same(at, page), &mut out);
        out
    }

    pub fn write(&mut self, at: u32, bytes: &[u8]) -> bool {
        self.0.write(at, bytes)
    }
}

/// The host's part. Every field of the core is named, so that a new one has to be thought of here: it is written, or it
/// says why not.
fn host(core: &mut Core, cpu: Cpu, now: u32, o: &mut Out) {
    core.import_state();
    let music = {
        let mixer = core.mixer.lock().unwrap();
        let left = CD_TRACK.get(core).wrapping_sub(now);
        mixer.cd.is_some().then(|| (CD_TRACK_NUMBER.get(core), left))
    };
    let Core {
        heap,
        // Named in the recording's head.
        rules: _,
        vfs,
        win,
        msgs,
        // A game that quits has no next frame.
        quit: _,
        // Times of the host: the game asks the tape.
        start: _,
        next_frame: _,
        frame_interval: _,
        tls,
        last_error,
        // Empty between two steps.
        notices: _,
        com,
        // For the player, not the game.
        ui: _,
        mixer,
        objects,
        cursor,
        keys,
        speed,
        click_aligned,
        block_edges,
        sys_cursor,
        reported_cursor,
        instant_build,
        // Read again from the files.
        ini: _,
        yielded_idle: _,
        idle_frames,
        // Of tests and of network games.
        lockstep: _,
        mp_trace: _,
        digest: _,
        netsync: _,
        skipped_steps: _,
        player_features,
        // Written anew with every picture.
        queue_row: _,
        // Of the menus and the saves: what is asked for there ends the recording.
        began: _,
        campaign_rules: _,
        campaign_chosen: _,
        campaign_screens,
        group_press,
        ram: _,
        bridge,
        tape: _,
        session: _,
        image: _,
        exe: _,
    } = core;
    o.num(now);
    cpu_out(cpu, o);
    o.num(heap.next);
    let mut sizes: Vec<_> = heap.sizes.iter().map(|(a, n)| (*a, *n)).collect();
    sizes.sort_unstable();
    pairs(o, &sizes);
    pairs(o, &heap.free_blocks.iter().map(|(a, n)| (*a, *n)).collect::<Vec<_>>());
    pairs(o, heap.quarantine.make_contiguous());
    o.bytes(vfs.cwd.as_bytes());
    o.num(vfs.next_handle());
    o.list(vfs.open_game_files().into_iter(), |o, (h, name, at)| {
        o.num(h);
        o.bytes(name.as_bytes());
        o.num(at);
    });
    o.num(vfs.own_texts);
    let mut classes: Vec<_> = win.classes.iter().collect();
    classes.sort_unstable();
    o.list(classes.into_iter(), |o, (name, proc_)| {
        o.bytes(name.as_bytes());
        o.num(*proc_);
    });
    o.list(win.windows.iter(), |o, w| o.num(w.proc_));
    o.list(msgs.iter(), |o, m| [m.hwnd, m.message, m.wparam, m.lparam].into_iter().for_each(|v| o.num(v)));
    o.list(tls.iter(), |o, v| o.num(*v));
    o.num(*last_error);
    o.num(objects.next_handle);
    o.num(objects.cd_tmsf);
    o.num(objects.command_line.map_or(0, |a| u64::from(a) + 1));

    let table = com.table.state();
    o.num(table.next_stub);
    o.list(table.methods.iter(), |o, (a, i, m)| {
        o.num(*a);
        o.bytes(i.as_bytes());
        o.bytes(m.as_bytes());
    });
    o.list(table.vtables.iter(), |o, (i, a)| {
        o.bytes(i.as_bytes());
        o.num(*a);
    });
    pairs(o, &table.refs);
    o.num(com.ddraw.display.0);
    o.num(com.ddraw.display.1);
    option(o, com.ddraw.primary);
    o.num(com.ddraw.frames_presented);
    let mut objs: Vec<_> = com.ddraw.objs.iter().collect();
    objs.sort_unstable_by_key(|e| *e.0);
    o.list(objs.into_iter(), |o, (at, obj)| {
        o.num(*at);
        match obj {
            Obj::DDraw => o.num(0u8),
            Obj::Surface(Surface { w, h, mem, palette, back, key }) => {
                o.num(1u8);
                [*w, *h, *mem].into_iter().for_each(|v| o.num(v));
                [*palette, *back, *key].into_iter().for_each(|v| option(o, v));
            }
            Obj::Palette(p) => {
                o.num(2u8);
                o.bytes(p);
            }
        }
    });
    let mut buffers: Vec<_> = com.dsound.buffers.iter().collect();
    buffers.sort_unstable_by_key(|e| *e.0);
    let mixer = mixer.lock().unwrap();
    o.list(buffers.into_iter(), |o, (at, Buffer { mem, size, primary })| {
        [*at, *mem, *size, u32::from(*primary)].into_iter().for_each(|v| o.num(v));
        // The samples are those in guest memory.
        let voice = mixer.voices.get(at);
        o.num(voice.is_some());
        if let Some(Voice { data: _, channels, rate, bits, volume, pan, freq, playing, looping, kind, pos }) = voice {
            o.num(*channels);
            o.num(*rate);
            o.num(*bits);
            o.signed(*volume);
            o.signed(*pan);
            option(o, *freq);
            o.num(*playing);
            o.num(*looping);
            o.num(kind_number(*kind));
            o.hash(pos.to_bits());
        }
    });
    o.num(kind_number(com.dsound.next_kind));
    o.num(music.is_some());
    if let Some((track, left)) = music {
        o.num(track);
        o.num(left);
    }

    for (x, y) in [*cursor, *reported_cursor] {
        o.signed(x);
        o.signed(y);
    }
    o.list(keys.iter(), |o, k| o.num(*k));
    o.hash(speed.to_bits());
    for f in [*click_aligned, *block_edges, *sys_cursor, *instant_build, *player_features, *campaign_screens] {
        o.num(f);
    }
    o.num(*idle_frames);
    group_press.to_words().into_iter().for_each(|w| o.num(w));
    let Apart { mark_ground, stuck_tasks, network_map, extra } = bridge.state().apart();
    mark_ground.iter().for_each(|g| o.bytes(g));
    o.list(stuck_tasks.iter(), |o, t| o.num(*t));
    o.num(match network_map {
        Game::Other => 0u8,
        Game::Skirmish => 1,
        Game::Network => 2,
    });
    o.bytes(&extra.to_bytes());
}

fn cpu_out(Cpu { regs, fpu }: Cpu, o: &mut Out) {
    let Regs { eax, ebx, ecx, edx, esi, edi, ebp, esp, eflags } = regs;
    [eax, ebx, ecx, edx, esi, edi, ebp, esp, eflags].into_iter().for_each(|v| o.num(v));
    let Fpu { cw, sw, empty, regs } = fpu;
    o.num(cw);
    o.num(sw);
    o.num(empty);
    regs.iter().for_each(|r| {
        o.hash(r.mant);
        o.num(r.se);
    });
}

fn cpu_in(i: &mut In) -> Option<Cpu> {
    let mut r = [0u32; 9];
    for v in &mut r {
        *v = i.num()?;
    }
    let [eax, ebx, ecx, edx, esi, edi, ebp, esp, eflags] = r;
    let regs = Regs { eax, ebx, ecx, edx, esi, edi, ebp, esp, eflags };
    let mut fpu = Fpu { cw: i.num()?, sw: i.num()?, empty: i.num()?, regs: [F80::default(); 8] };
    for r in &mut fpu.regs {
        *r = F80 { mant: i.hash()?, se: i.num()? };
    }
    Some(Cpu { regs, fpu })
}

fn pairs(o: &mut Out, v: &[(u32, u32)]) {
    o.list(v.iter(), |o, (a, b)| {
        o.num(*a);
        o.num(*b);
    });
}

fn pairs_in(i: &mut In) -> Option<Vec<(u32, u32)>> {
    i.list(|i| Some((i.num()?, i.num()?)))
}

fn option(o: &mut Out, v: Option<u32>) {
    o.num(v.map_or(0, |v| u64::from(v) + 1));
}

fn option_in(i: &mut In) -> Option<Option<u32>> {
    match i.u64()? {
        0 => Some(None),
        v => u32::try_from(v - 1).ok().map(Some),
    }
}

fn kind_number(k: Kind) -> u8 {
    match k {
        Kind::Effect => 0,
        Kind::Speech => 1,
        Kind::Hammer => 2,
    }
}

fn kind_in(i: &mut In) -> Option<Kind> {
    [Kind::Effect, Kind::Speech, Kind::Hammer].get(i.num::<usize>()?).copied()
}

/// Has the machine go on from the state `host`, with the memory `ram`: a fresh one's and the pieces written to it. It
/// must wait in the game's main loop. Answers the clock's time there; `None` if the state cannot be read, or if the
/// machine waits elsewhere. It is of no use then.
pub fn thaw(m: &mut dyn Driver, host: &[u8], ram: Fresh) -> Option<u32> {
    let mut i = In(host);
    let i = &mut i;
    let now = i.num()?;
    let cpu = cpu_in(i)?;
    if cpu.regs.esp != m.cpu().regs.esp {
        return None;
    }
    m.set_cpu(cpu);
    let core = m.core_mut();
    core.ram = ram.0.ram;
    let check = core.bridge.check;
    core.bridge = Bridge::default();
    core.bridge.check = check;
    core.heap.next = i.num()?;
    core.heap.sizes = pairs_in(i)?.into_iter().collect();
    core.heap.free_blocks = pairs_in(i)?.into_iter().collect();
    core.heap.quarantine = pairs_in(i)?.into();
    core.heap.quarantine_bytes = core.heap.quarantine.iter().map(|b| u64::from(b.1)).sum();
    core.vfs.cwd = i.string()?;
    core.vfs.set_next_handle(i.num()?);
    let files = i.list(|i| Some((i.num()?, i.string()?, i.num()?)))?;
    core.vfs.own_texts = i.flag()?;
    if !core.vfs.reopen_game_files(files) {
        return None;
    }
    core.win.classes = i.list(|i| Some((i.string()?, i.num()?)))?.into_iter().collect();
    core.win.windows = i.list(|i| Some(Window { proc_: i.num()? }))?;
    let msg = |i: &mut In| Some(Msg { hwnd: i.num()?, message: i.num()?, wparam: i.num()?, lparam: i.num()? });
    core.msgs = i.list(msg)?.into();
    core.tls = i.list(In::num)?;
    core.last_error = i.num()?;
    core.objects.next_handle = i.num()?;
    core.objects.cd_tmsf = i.flag()?;
    core.objects.command_line = option_in(i)?;

    let table = TableState {
        next_stub: i.num()?,
        methods: i.list(|i| Some((i.num()?, i.string()?, i.string()?)))?,
        vtables: i.list(|i| Some((i.string()?, i.num()?)))?,
        refs: pairs_in(i)?,
    };
    core.com.table = Table::from_state(&table)?;
    core.com.ddraw.display = (i.num()?, i.num()?);
    core.com.ddraw.primary = option_in(i)?;
    core.com.ddraw.frames_presented = i.num()?;
    let object = |i: &mut In| {
        let at: u32 = i.num()?;
        let obj = match i.u64()? {
            0 => Obj::DDraw,
            1 => Obj::Surface(Surface {
                w: i.num()?,
                h: i.num()?,
                mem: i.num()?,
                palette: option_in(i)?,
                back: option_in(i)?,
                key: option_in(i)?,
            }),
            2 => Obj::Palette(i.bytes()?.try_into().ok()?),
            _ => return None,
        };
        Some((at, obj))
    };
    core.com.ddraw.objs = i.list(object)?.into_iter().collect();
    let buffer = |i: &mut In| {
        let (at, b) = (i.num::<u32>()?, Buffer { mem: i.num()?, size: i.num()?, primary: i.flag()? });
        let voice = match i.flag()? {
            false => None,
            true => Some(Voice {
                channels: i.num()?,
                rate: i.num()?,
                bits: i.num()?,
                volume: i.signed()?,
                pan: i.signed()?,
                freq: option_in(i)?,
                playing: i.flag()?,
                looping: i.flag()?,
                kind: kind_in(i)?,
                pos: f64::from_bits(i.hash()?),
                ..Voice::new(0)
            }),
        };
        Some((at, b, voice))
    };
    let buffers = i.list(buffer)?;
    core.com.dsound.next_kind = kind_in(i)?;
    let music = if i.flag()? { Some((i.num::<u32>()?, i.num::<u32>()?)) } else { None };
    let mixer = core.mixer.clone();
    {
        let mut mixer = mixer.lock().unwrap();
        (mixer.voices, mixer.cd) = Default::default();
        core.com.dsound.buffers.clear();
        for (at, b, voice) in buffers {
            core.com.dsound.buffers.insert(at, b);
            if let Some(mut v) = voice {
                v.data = vec![0; b.size as usize];
                core.read(b.mem, &mut v.data);
                mixer.voices.insert(at, v);
            }
        }
    }

    core.cursor = (i.signed()?, i.signed()?);
    core.reported_cursor = (i.signed()?, i.signed()?);
    core.keys = i.list(In::flag)?.try_into().ok()?;
    core.speed = f64::from_bits(i.hash()?);
    core.click_aligned = i.flag()?;
    core.block_edges = i.flag()?;
    core.sys_cursor = i.flag()?;
    core.instant_build = i.flag()?;
    core.player_features = i.flag()?;
    core.campaign_screens = i.flag()?;
    core.idle_frames = i.num()?;
    let mut words = [0; 5];
    for w in &mut words {
        *w = i.num()?;
    }
    core.group_press = GroupPress::from_words(words);
    let apart = Apart {
        mark_ground: [i.bytes()?.to_vec(), i.bytes()?.to_vec(), i.bytes()?.to_vec()],
        stuck_tasks: i.list(In::num)?,
        network_map: *[Game::Other, Game::Skirmish, Game::Network].get(i.num::<usize>()?)?,
        extra: Extra::from_bytes(i.bytes()?).ok().filter(|e| e.1.is_empty())?.0,
    };
    core.import_state();
    core.bridge.state_mut().set_apart(apart);
    core.skipped_steps = 0;
    (core.quit, core.began, core.campaign_chosen) = (false, None, None);
    if let Some((track, left)) = music {
        play_music(core, track, left);
    }
    Some(now)
}

/// The music goes on where it was, `left` ms before the track's end. Only heard: the game does not ask for it.
fn play_music(core: &mut Core, track: u32, left: u32) {
    let format = std::mem::replace(&mut core.objects.cd_tmsf, false);
    let mut say = |command: &str| core.services().win32.mci_send_string(command, 16);
    let (_, length) = say(&format!("status cd length track {track}"));
    say(&format!("play cd from {track}"));
    core.objects.cd_tmsf = format;
    let length = String::from_utf8_lossy(&length).trim_end_matches('\0').parse().unwrap_or(0u32);
    let mut skip = u64::from(length.saturating_sub(left)) * u64::from(rl_host::audio::OUT_RATE) / 1000 * 2;
    let mut mixer = core.mixer.lock().unwrap();
    let mut samples = vec![0; 1 << 16];
    while let Some(cd) = mixer.cd.as_mut().filter(|_| skip > 0) {
        let n = skip.min(samples.len() as u64);
        if !cd.pull(&mut samples[..n as usize]) {
            break;
        }
        skip -= n;
    }
}

#[cfg(test)]
#[path = "state_tests.rs"]
mod tests;
