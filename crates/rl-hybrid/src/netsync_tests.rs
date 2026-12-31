//! What the two-copy tests of `netsync.rs` leave out: lost sessions, bad frames and snapshots, the
//! computer clans' checks, the map and content hashes.

use super::tests::{Queue, copy, queue, shared, step};
use super::*;
use crate::core::{wr_bytes, wr32};
use crate::env_tests::temp_dir;
use crate::testing::com_core;
use rl_game::layout::players::PLAYERS_PTR;
use rl_host::dplay::{Event, Network, Objects};
use std::cell::Cell;
use std::rc::Rc;

/// A peer's end of a session that is over after `left` more looks at its players.
struct Leaving(Rc<Cell<u32>>);

impl Network for Leaving {
    fn players(&self) -> Vec<(u32, String, bool)> {
        if self.0.get() == 0 {
            return Vec::new();
        }
        self.0.set(self.0.get() - 1);
        vec![(1, "peer".into(), true)]
    }
    fn sessions(&self) -> Vec<rl_host::dplay::SessionInfo> {
        Vec::new()
    }
    fn next_event(&self) -> Option<Event> {
        None
    }
}

/// Host and peer in the game, past the start.
fn pair() -> (Core, Core, Queue, Queue) {
    let (a, b): (Queue, Queue) = Default::default();
    let (mut host, mut peer) = (copy(true, &a, &b), copy(false, &b, &a));
    end_frame(&mut host);
    end_frame(&mut peer);
    for uc in [&mut host, &mut peer] {
        wr_bytes(uc, SCREEN, &[0]);
        end_frame(uc);
    }
    (host, peer, a, b)
}

#[test]
fn a_session_that_ends_forgets_the_game() {
    let (mut host, mut peer, ..) = pair();
    step(&mut host, &mut peer, 11);
    host.netsync.ai_option = true;
    host.netsync.desyncs = 3;
    host.netsync.config.every = 5;
    host.com.dplay = Objects::new(Leaving(Rc::new(Cell::new(0))));
    wr_bytes(&mut host, SCREEN, &[9]);
    end_frame(&mut host);
    let n = &host.netsync;
    assert_eq!((n.desyncs, n.last_counter, n.own.len(), n.ai_clans), (0, None, 0, 0));
    assert_eq!((n.enabled, n.ai_option, n.config.every, n.prev_screen), (true, true, 5, 9));
    assert_eq!(n.image, [(0x496000, 0x4a0000)]);
}

#[test]
fn a_peer_gives_up_when_the_host_is_gone() {
    // The start: the session ends while the peer waits.
    let (a, b): (Queue, Queue) = Default::default();
    let mut peer = copy(false, &b, &a);
    end_frame(&mut peer);
    wr_bytes(&mut peer, SCREEN, &[0]);
    wr32(&mut peer, GAME_SEED, 5);
    let looks = Rc::new(Cell::new(1));
    peer.com.dplay = Objects::new(Leaving(looks.clone()));
    game_start(&mut peer, false);
    assert_eq!((rd32(&peer, GAME_SEED), looks.get()), (5, 0));
    // A computer clan's tick is then run here, and counted.
    peer.netsync.ai_clans = 0b100;
    peer.com.dplay = Objects::new(Leaving(Rc::new(Cell::new(1))));
    assert_eq!(ai_tick_begin(&mut peer, 2), AiTick::Run);
    assert_eq!(peer.netsync.ai_stats.ran_here, 1);
    // A resync that never comes changes nothing.
    peer.com.dplay = Objects::new(Leaving(Rc::new(Cell::new(0))));
    resync(&mut peer, false, 20);
    assert_eq!((peer.netsync.resyncs, peer.netsync.last_resync), (0, 0));
}

/// The frames that reached `inbox`'s owner.
fn frames(q: &Queue) -> Vec<Vec<u8>> {
    q.borrow().iter().filter_map(|e| if let Event::Sync { data, .. } = e { Some(data.clone()) } else { None }).collect()
}

#[test]
fn a_snapshot_of_another_step_or_layout_is_not_loaded() {
    let (mut host, mut peer, a, b) = pair();
    wr32(&mut host, 0x497000, 0x1111);
    let send_snapshot = |host: &mut Core, step| {
        b.borrow_mut().clear();
        resync(host, true, step);
        assert_eq!(frames(&b).len(), 1);
    };
    // Of a later step than the one waited for.
    send_snapshot(&mut host, 20);
    resync(&mut peer, false, 19);
    assert_eq!((peer.netsync.resyncs, rd32(&peer, 0x497000)), (0, 0));
    // The peer's memory is cut up differently (another local block).
    send_snapshot(&mut host, 21);
    peer.alloc(64);
    resync(&mut peer, false, 21);
    assert_eq!((peer.netsync.resyncs, rd32(&peer, 0x497000)), (0, 0));
    assert!(a.borrow().is_empty());
    // A frame that is no snapshot.
    let ranges = vec![(0x496000, 0x496004)];
    assert_eq!(load(&mut peer, &[SNAPSHOT, 0, 0], &ranges), Err("a bad snapshot frame".into()));
}

#[test]
fn loading_reports_the_bytes_that_differed_as_merged_spans() {
    let mut c = com_core();
    let ranges: Vec<(u32, u32)> = vec![(0x497000, 0x497040), (0x497040, 0x497080)];
    let mut raw = vec![0u8; 0x80];
    // 15 bytes apart merge, 16 do not; a new range starts a new span.
    for i in [0, 15, 32, 0x3f, 0x40] {
        raw[i] = 1;
    }
    let mut f = vec![SNAPSHOT];
    f.extend_from_slice(&7u32.to_le_bytes());
    extra_out(&mut f, Some(&queue(4)));
    f.extend_from_slice(&2u32.to_le_bytes());
    for &(lo, hi) in &ranges {
        f.extend_from_slice(&lo.to_le_bytes());
        f.extend_from_slice(&hi.to_le_bytes());
    }
    f.extend_from_slice(&0x80u32.to_le_bytes());
    f.extend_from_slice(&miniz_oxide::deflate::compress_to_vec(&raw, 1));
    let (bytes, spans) = load(&mut c, &f, &ranges).unwrap();
    assert_eq!(bytes, 5);
    assert_eq!(spans, [(0x497000, 0x497010), (0x497020, 0x497021), (0x49703f, 0x497040), (0x497040, 0x497041)]);
    assert_eq!(rd_bytes(&c, 0x497000, 0x80), raw);
    assert_eq!(load(&mut c, &f, &ranges).unwrap(), (0, vec![]));
}

#[test]
fn a_resync_step_already_gone_is_dropped() {
    let (mut host, mut peer, ..) = pair();
    peer.netsync.resync_at = Some(10);
    step(&mut host, &mut peer, 11);
    assert_eq!((peer.netsync.resync_at, peer.netsync.resyncs), (None, 0));
}

#[test]
fn a_mismatch_is_only_logged_without_resync_and_later_steps_wait() {
    let (mut host, _, a, b) = pair();
    host.netsync.config.resync = false;
    host.netsync.own.insert(5, 1);
    host.netsync.theirs = vec![(1, 5, 2), (1, 30, 9), (1, 4, 9)];
    compare(&mut host, 10);
    assert_eq!((host.netsync.desyncs, host.netsync.resync_at), (1, None));
    assert_eq!(host.netsync.theirs, [(1, 30, 9)], "a step not reached yet is kept, one long gone is not");
    // With resync on and one asked for already, no second one.
    host.netsync.config.resync = true;
    host.netsync.resync_at = Some(12);
    host.netsync.theirs = vec![(1, 5, 2)];
    b.borrow_mut().clear();
    compare(&mut host, 10);
    assert_eq!((host.netsync.desyncs, host.netsync.resync_at), (2, Some(12)));
    assert!(frames(&b).is_empty() && a.borrow().is_empty());
}

#[test]
fn the_host_keeps_only_the_last_64_hashes() {
    let (mut host, mut peer, ..) = pair();
    for n in 11..=80 {
        step(&mut host, &mut peer, n);
    }
    let own: Vec<u32> = host.netsync.own.keys().copied().collect();
    assert_eq!((own.len(), own[0], own[63]), (64, 17, 80));
    assert_eq!(host.netsync.desyncs, 0);
}

#[test]
fn steps_between_checks_are_not_hashed() {
    let (mut host, mut peer, ..) = pair();
    for uc in [&mut host, &mut peer] {
        uc.netsync.config.every = 3;
    }
    for n in 11..=16 {
        step(&mut host, &mut peer, n);
    }
    assert_eq!(host.netsync.own.keys().copied().collect::<Vec<_>>(), [12, 15]);
    host.netsync.own.clear();
    host.netsync.config.every = 0;
    step(&mut host, &mut peer, 18);
    assert!(host.netsync.own.is_empty());
}

#[test]
fn unknown_and_cut_sync_frames_are_ignored() {
    let (mut host, _, a, _) = pair();
    for data in [vec![], vec![99, 1, 2], vec![CHECK, 1], vec![START, 1], vec![RESYNC_AT], vec![AI_DELTA, 1]] {
        a.borrow_mut().push_back(Event::Sync { from: 1, data });
    }
    take_inbox(&mut host);
    let n = &host.netsync;
    assert!(n.theirs.is_empty() && n.start.is_none() && n.resync_at.is_none() && n.ai_deltas.is_empty());
}

/// Host and peer whose clan 2 is the computer's.
fn clans() -> (Core, Core, Queue, Queue) {
    let (mut host, mut peer, a, b) = pair();
    for uc in [&mut host, &mut peer] {
        wr32(uc, PLAYERS_PTR.addr, 0x497800);
        set_computer_clans(uc, 0b100);
    }
    (host, peer, a, b)
}

#[test]
fn a_tick_that_bypasses_the_write_log_or_changes_the_heap_is_counted() {
    let (mut host, _, _, b) = clans();
    assert_eq!(ai_tick_begin(&mut host, 2), AiTick::Record);
    let full = Some(memory_now(&host, false));
    host.netsync.ai_snapshot.as_mut().unwrap().full = full;
    wr_bytes(&mut host, 0x497000, &[1]);
    host.alloc(16);
    host.netsync.ai_stats.ticks = 299;
    ai_tick_end(&mut host, 2);
    let s = host.netsync.ai_stats;
    assert_eq!((s.missed, s.heap, s.ticks, s.spans), (1, 1, 300, 0));
    assert_eq!(frames(&b).last().unwrap()[0], AI_DELTA);
    // A logged write is not missed; the end of another clan's tick sends nothing.
    assert_eq!(ai_tick_begin(&mut host, 2), AiTick::Record);
    let full = Some(memory_now(&host, false));
    host.netsync.ai_snapshot.as_mut().unwrap().full = full;
    crate::flat::mem_write(&mut host, 0x497004, &[2]);
    ai_tick_end(&mut host, 2);
    assert_eq!((host.netsync.ai_stats.missed, host.netsync.ai_stats.heap), (1, 1));
    let sent = frames(&b).len();
    assert_eq!(ai_tick_begin(&mut host, 2), AiTick::Record);
    ai_tick_end(&mut host, 3);
    ai_tick_end(&mut host, 2);
    assert_eq!(frames(&b).len(), sent);
}

#[test]
fn a_peer_writes_the_delta_of_its_step_and_drops_older_ones() {
    let (_, mut peer, _, _) = clans();
    wr32(&mut peer, STEP_COUNTER, 30);
    let notice = AiNotice { clan: 1, kind: 2, value: 3, slots: true };
    let good = ai_delta_frame(30, 2, &[notice], Some(&queue(9)), &[(0x497000, vec![5, 6])]);
    peer.netsync.ai_deltas =
        vec![(29, 2, ai_delta_frame(29, 2, &[], None, &[(0x497008, vec![1])])), (30, 2, good), (31, 2, vec![])];
    peer.netsync.ai_stats.ticks = 299;
    assert_eq!(ai_tick_begin(&mut peer, 2), AiTick::Applied);
    assert_eq!((rd_bytes(&peer, 0x497000, 2), rd_bytes(&peer, 0x497008, 1)), (vec![5, 6], vec![0]));
    assert_eq!(*peer.bridge.extra(), queue(9));
    assert_eq!(peer.netsync.ai_notices_in, [notice]);
    assert_eq!(peer.netsync.ai_stats.ticks, 300);
    assert_eq!(peer.netsync.ai_deltas.iter().map(|d| d.0).collect::<Vec<_>>(), [31]);
    // A frame that does not parse is skipped, not run here.
    peer.netsync.ai_deltas = vec![(30, 2, vec![AI_DELTA])];
    assert_eq!(ai_tick_begin(&mut peer, 2), AiTick::Applied);
    assert_eq!(peer.netsync.ai_stats.ticks, 300);
}

#[test]
fn delta_frames_with_wrong_lengths_are_refused() {
    let f = ai_delta_frame(1, 2, &[], None, &[(0x100, vec![1, 2, 3])]);
    assert!(parse_ai_delta(&f).is_some());
    let at = 11;
    for len in [10u32, 12] {
        let mut g = f.clone();
        g[at..at + 4].copy_from_slice(&len.to_le_bytes());
        assert_eq!(parse_ai_delta(&g), None, "{len}");
    }
    assert_eq!(parse_ai_delta(&f[..6]), None);
    let notices = [AiNotice { clan: 1, kind: 2, value: 3, slots: false }; 300];
    let (got, ..) = parse_ai_delta(&ai_delta_frame(1, 2, &notices, None, &[])).unwrap();
    assert_eq!(got.len(), 255, "one byte counts them");
}

#[test]
fn the_map_is_read_where_the_game_reads_it() {
    let dir = temp_dir("map");
    for d in ["game/NET", "cd/NET"] {
        std::fs::create_dir_all(dir.join(d)).unwrap();
    }
    std::fs::write(dir.join("game/NET/MINE.NET"), b"mine").unwrap();
    std::fs::write(dir.join("cd/NET/MAP1.WRL"), b"disc").unwrap();
    let mut c = com_core();
    c.vfs = rl_host::vfs::Vfs::new(dir.join("game"), dir.join("cd"), dir.join("user"));
    let put = |c: &mut Core, at, s: &str| wr_bytes(c, at, format!("{s}\0").as_bytes());
    put(&mut c, 0x494b3e, ".net");
    put(&mut c, 0x494b43, "NET\\");
    put(&mut c, 0x509494, "C:\\");
    put(&mut c, 0x509594, "D:\\");
    let hash = |c: &mut Core, name: &str| {
        put(c, LOBBY_MESSAGE, name);
        map_hash(c)
    };
    let h = |d: &[u8]| crate::lockstep::hash_bytes(d.len() as u64, d);
    assert_eq!(hash(&mut c, "MINE.NET"), ("C:\\NET\\MINE.NET".into(), h(b"mine")));
    assert_eq!(hash(&mut c, "MAP1.WRL"), ("D:\\NET\\MAP1.WRL".into(), h(b"disc")));
    assert_eq!(hash(&mut c, "NO"), ("D:\\NET\\NO".into(), 0));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn the_content_hash_covers_the_exe_rules_and_network_maps() {
    let dir = temp_dir("content");
    std::fs::create_dir_all(dir.join("WORLD/NET")).unwrap();
    let vfs = rl_host::vfs::Vfs::new(dir.clone(), dir.clone(), dir.join("user"));
    let write = |f: &str, d: &[u8]| std::fs::write(dir.join(f), d).unwrap();
    let mut seen = vec![content_hash(&vfs, b"exe"), content_hash(&vfs, b"exf")];
    for f in ["RISING.INI", "RISING.RUL", "MONSTRE.INI", "WORLD/NET/A.NET", "WORLD/NET/B.NET"] {
        write(f, b"1");
        seen.push(content_hash(&vfs, b"exe"));
        write(f, b"2");
        seen.push(content_hash(&vfs, b"exe"));
    }
    let n = seen.len();
    seen.sort_unstable();
    seen.dedup();
    assert_eq!(seen.len(), n, "every change tells");
    let now = content_hash(&vfs, b"exe");
    write("OTHER.TXT", b"x");
    write("WORLD/NET/C.TXT", b"x");
    assert_eq!(content_hash(&vfs, b"exe"), now);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn the_content_hash_covers_every_file_of_the_mods_but_not_their_names() {
    let dir = temp_dir("content-mods");
    let write = |f: &str, d: &str| {
        std::fs::create_dir_all(dir.join(f).parent().unwrap()).unwrap();
        std::fs::write(dir.join(f), d).unwrap();
    };
    for f in ["RISING.INI", "TEXTES.TXT", "WORLD/MONDE02.TXT", "WORLD/NET/T.TXT"] {
        write(&format!("game/{f}"), "game");
    }
    let hash = |mods: &str| {
        let mut v = rl_host::vfs::Vfs::new(dir.join("game"), dir.join("cd"), dir.join("user"));
        v.load_mods(&dir.join(mods));
        content_hash(&v, b"exe")
    };
    std::fs::create_dir_all(dir.join("none/m")).unwrap();
    let none = hash("none");
    let plain = rl_host::vfs::Vfs::new(dir.join("game"), dir.join("cd"), dir.join("user"));
    assert_eq!(none, content_hash(&plain, b"exe"), "without mods the hash is what it always was");
    // The rules, and a text no rule depends on.
    write("a/m/RISING.INI", "mod");
    write("b/m/TEXTES.TXT", "mod");
    write("c/m/TEXTES.TXT", "other");
    write("d/m/WORLD/MONDE02.TXT", "mod");
    let mut seen = vec![none, hash("a"), hash("b"), hash("c"), hash("d")];
    // The same files from mods of other names, or another order that gives the same.
    write("e/x/TEXTES.TXT", "other");
    write("e/y/textes.txt", "mod");
    assert_eq!(hash("e"), hash("b"));
    seen.sort_unstable();
    seen.dedup();
    assert_eq!(seen.len(), 5, "every difference tells");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_network_game_is_one_the_sync_watches() {
    let (mut host, ..) = pair();
    assert!(network_game(&host));
    host.netsync.enabled = false;
    assert!(!network_game(&host));
    host.netsync.enabled = true;
    wr_bytes(&mut host, NETWORK, &[0]);
    assert!(!network_game(&host));
    wr_bytes(&mut host, NETWORK, &[1]);
    host.com.dplay = Objects::new(Leaving(Rc::new(Cell::new(0))));
    assert!(!network_game(&host));
    assert!(shared(&host) != 0);
}

/// What the game has besides its memory (P6-41) is compared like the memory, and comes with the host's.
#[test]
fn a_drift_outside_the_memory_is_found_and_repaired() {
    let (mut host, mut peer, ..) = pair();
    *host.bridge.extra_mut() = queue(4);
    step(&mut host, &mut peer, 13);
    step(&mut host, &mut peer, 14);
    assert_ne!(host.netsync.desyncs, 0);
    (15..=17).for_each(|n| step(&mut host, &mut peer, n));
    assert_eq!(peer.netsync.resyncs, 1);
    assert_eq!(*peer.bridge.extra(), queue(4));
    // Also when it is the peer that has something.
    let found = host.netsync.desyncs;
    *host.bridge.extra_mut() = Extra::default();
    (18..=22).for_each(|n| step(&mut host, &mut peer, n));
    assert!(host.netsync.desyncs > found && peer.bridge.extra().is_empty());
}

/// A computer clan's tick that changes it tells the peers.
#[test]
fn the_hosts_ai_tick_carries_what_it_changed_outside_the_memory() {
    let (mut host, _, _, b) = clans();
    let sent = |host: &mut Core, change: &dyn Fn(&mut Core)| {
        b.borrow_mut().clear();
        assert_eq!(ai_tick_begin(host, 2), AiTick::Record);
        change(host);
        ai_tick_end(host, 2);
        parse_ai_delta(&frames(&b)[0]).unwrap().1
    };
    assert_eq!(sent(&mut host, &|_| {}), None);
    assert_eq!(sent(&mut host, &|c| *c.bridge.extra_mut() = queue(4)), Some(queue(4)));
    assert_eq!(sent(&mut host, &|_| {}), None);
    assert_eq!(sent(&mut host, &|c| *c.bridge.extra_mut() = Extra::default()), Some(Extra::default()));
}

/// Fix C55: the peer starts with the host's N, a repair waits for the records on their way, and nothing is left of it when
/// the session is over.
#[test]
fn commands_are_sent_as_far_ahead_as_the_host_says() {
    use rl_game::rules::{Profile, Rules};
    let start = |rules: Rules| {
        let (a, b): (Queue, Queue) = Default::default();
        let (mut host, mut peer) = (copy(true, &a, &b), copy(false, &b, &a));
        host.netsync.config.ahead = crate::pacer::Forced::parse("4");
        for uc in [&mut host, &mut peer] {
            uc.rules = rules;
            end_frame(uc);
        }
        for uc in [&mut host, &mut peer] {
            wr_bytes(uc, SCREEN, &[0]);
            end_frame(uc);
        }
        (host, peer)
    };
    let (mut host, mut peer) = start(Profile::Fixed.into());
    for uc in [&host, &peer] {
        assert!(uc.bridge.ahead().is_on());
        assert_eq!(uc.bridge.ahead().delay(), 4);
    }
    step(&mut host, &mut peer, 11);
    assert_eq!(host.netsync.desyncs, 0);
    peer.com.dplay = Objects::new(Leaving(Rc::new(Cell::new(0))));
    end_frame(&mut peer);
    assert!(!peer.bridge.ahead().is_on());
    let (host, peer) = start(Rules::default());
    assert!(!host.bridge.ahead().is_on() && !peer.bridge.ahead().is_on());
}

/// The time of a step is that of the setting: the program sets [`Core::frame_interval`] to nothing.
#[test]
fn the_first_n_covers_the_way_to_the_peer() {
    struct Slow;
    impl Network for Slow {
        fn sessions(&self) -> Vec<rl_host::dplay::SessionInfo> {
            Vec::new()
        }
        fn players(&self) -> Vec<(u32, String, bool)> {
            Vec::new()
        }
        fn next_event(&self) -> Option<Event> {
            None
        }
        fn hosting(&self) -> bool {
            true
        }
        fn round_trips(&self) -> Vec<Vec<std::time::Duration>> {
            vec![vec![std::time::Duration::from_millis(100); 3]]
        }
    }
    let mut c = crate::testing::bare_core();
    c.rules = rl_game::rules::Profile::Fixed.into();
    c.com.dplay = Objects::new(Slow);
    c.frame_interval = std::time::Duration::ZERO;
    for (speed, clans, want) in [(1.0, 0, 2), (2.0, 0, 3), (1.0, 4, 3)] {
        c.speed = speed;
        c.netsync.ai_clans = clans;
        assert_eq!(crate::pacer::begin(&mut c, None), want, "speed {speed}, computer clans {clans:#x}");
        assert_eq!(c.bridge.ahead().delay(), want);
    }
    c.rules = Default::default();
    assert_eq!(crate::pacer::begin(&mut c, None), 0);
}

/// Nobody waits for a host whose end is known already, though the list of players is still there.
#[test]
fn a_lost_session_ends_a_wait_at_once() {
    let (_, mut peer, _, inbox) = pair();
    assert!(in_session(&peer));
    inbox.borrow_mut().push_back(Event::SessionLost);
    let t0 = Instant::now();
    assert!(!wait_for(&mut peer, "test", |_| false));
    assert!(t0.elapsed() < WAIT / 4);
    assert!(peer.com.dplay.is_lost(), "the game still has to hear of it");
}
