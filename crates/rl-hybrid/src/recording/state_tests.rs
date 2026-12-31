use super::*;
use crate::core::{AsCore, rd_bytes, wr_bytes};
use crate::flat::tests::flat;
use rl_game::bridge::Apart;
use rl_game::buildings::rally::{Rally, Target};
use rl_host::ddraw::NewSurface;
use rl_host::dsound::{Format, NewBuffer};

/// Program 6, where the player's directory is not the game's.
fn machine() -> crate::flat::FlatMachine {
    let mut m = flat(6);
    let user = m.core().exe.with_file_name("user");
    m.core_mut().vfs.overlay = user;
    m
}

/// Gives everything in the core that a recording keeps a value of its own.
fn fill(core: &mut Core) {
    let mut s = core.services();
    let dd = s.ddraw.create(s.heap).1;
    s.ddraw.set_display_mode(dd, 640, 480, 8);
    let screen =
        s.ddraw.create_surface(s.heap, dd, &NewSurface { caps: 0x200, width: 0, height: 0, ..Default::default() });
    let other =
        s.ddraw.create_surface(s.heap, dd, &NewSurface { caps: 0x40, width: 32, height: 16, ..Default::default() });
    let palette = s.ddraw.create_palette(s.heap, dd, 0, &[9; 1024]);
    let ds = s.dsound.create(s.heap).1;
    let format = Some(Format { channels: 1, rate: 22050, bits: 8 });
    let sound = s.dsound.create_sound_buffer(s.heap, ds, &NewBuffer { flags: 0xe0, bytes: 300, format }).1;
    s.dsound.set_volume(sound, (-700i32) as u32);
    s.dsound.play(sound, 1);
    let blocks = [100, 200, 300].map(|n| s.heap.alloc(n));
    s.heap.free(blocks[1]);
    let file = s.win32.create_file("TEST.EXE", 0x8000_0000, 0, 3, 0);
    s.win32.set_file_pointer(file, 0x41, 0);
    drop(s);
    assert!([screen.1, other.1, palette.1, sound, blocks[2], file].iter().all(|&v| v != 0 && v != u32::MAX));
    wr_bytes(core, blocks[2], b"in the heap");
    let mem = core.com.dsound.buffers[&sound].mem;
    wr_bytes(core, mem, &[7; 300]);
    core.com.ddraw.frames_presented = 1234;
    core.com.dsound.next_kind = Kind::Speech;
    core.mixer.lock().unwrap().voices.get_mut(&sound).unwrap().pos = 12.25;
    core.vfs.cwd = "D:\\WORLD".into();
    core.vfs.own_texts = true;
    core.win.classes.insert("RISING".into(), 0x401010);
    crate::input::post(core, 0x201, 3, 0x0010_0020);
    core.tls.push(77);
    core.last_error = 18;
    core.objects.next_handle += 5;
    core.objects.cd_tmsf = true;
    core.objects.command_line = Some(0x1000_0010);
    (core.cursor, core.reported_cursor) = ((-3, 40), (5, 6));
    core.keys[0x41] = true;
    core.speed = 1.5;
    for f in [
        &mut core.click_aligned,
        &mut core.block_edges,
        &mut core.sys_cursor,
        &mut core.instant_build,
        &mut core.player_features,
        &mut core.campaign_screens,
    ] {
        *f = !*f;
    }
    // Freed long ago: may be handed out again.
    core.heap.free_blocks.insert(rl_mem::HEAP_BASE + 0x5000, 64);
    core.idle_frames = 3;
    core.group_press = GroupPress::from_words([6, 2, 1, 4, 99]);
    core.bridge.state_mut().set_apart(Apart {
        mark_ground: [vec![1], vec![2, 2], vec![]],
        stuck_tasks: vec![4, 5],
        network_map: Game::Skirmish,
        extra: Extra {
            rally: vec![Rally { building: 7, clan: 0, target: Target::Building { id: 2, tile: 0x102 } }],
            ..Extra::default()
        },
    });
    core.bridge.state_mut().rng.seed = 0x1234;
}

#[test]
fn another_machine_takes_the_whole_state_over() {
    let mut a = machine();
    a.step().unwrap();
    fill(a.core_mut());
    a.core_mut().export_state();
    a.core_mut().import_state();
    let mut cpu = a.cpu();
    (cpu.regs.eax, cpu.fpu.cw) = (0x55, 0x27f);
    a.set_cpu(cpu);
    let kept = freeze(&mut a, 5000);
    let fresh = || Fresh::new(&std::fs::read(&a.core().exe).unwrap()).unwrap();
    let with_ram = |f: &Frozen| {
        let mut ram = fresh();
        f.ram.iter().for_each(|(at, b)| assert!(ram.write(*at, b)));
        ram
    };

    let mut b = machine();
    b.step().unwrap();
    // What the machine had before does not matter.
    wr_bytes(b.core_mut(), rl_mem::HEAP_BASE + 0x7000, b"left over");
    b.core_mut().keys[9] = true;
    assert_eq!(thaw(&mut b, &kept.host, with_ram(&kept)), Some(5000));
    let again = freeze(&mut b, 5000);
    assert_eq!(again.host, kept.host);
    assert!(again.ram == kept.ram, "the memory differs");
    assert!(!b.core().bridge.extra().is_empty() && b.core().bridge.extra() == a.core().bridge.extra());
    assert_eq!((b.cpu().regs.eax, b.core().bridge.state().rng.seed, b.core().keys[9]), (0x55, 0x1234, false));
    let sample = |m: &crate::flat::FlatMachine| {
        let mixer = m.core().mixer.lock().unwrap();
        let v = mixer.voices.values().next().unwrap();
        (v.data.clone(), v.playing, v.volume, v.pos, v.rate)
    };
    assert_eq!(sample(&b), (vec![7; 300], true, -700, 12.25, 22050));
    assert_eq!(rd_bytes(b.core(), rl_mem::HEAP_BASE + 0x7000, 9), [0; 9]);

    // The game's file is open at the same place, under the same handle.
    let files = b.core().vfs.open_game_files();
    assert_eq!((files.len(), files[0].1.as_str(), files[0].2), (1, "C:\\RISING\\TEST.EXE", 0x41));
    assert_eq!(b.core_mut().services().win32.read_file(files[0].0, 2), (1, b"E\0".to_vec()));
    let mut gone = machine();
    gone.step().unwrap();
    std::fs::remove_file(&gone.core().exe).unwrap();
    assert_eq!(thaw(&mut gone, &kept.host, with_ram(&kept)), None, "the file is not there");

    // Cut short anywhere, it is refused; and by a machine that waits somewhere else.
    for n in (0..kept.host.len()).step_by(kept.host.len() / 50) {
        assert_eq!(thaw(&mut b, &kept.host[..n], fresh()), None, "{n} bytes");
    }
    let mut elsewhere = machine();
    let mut cpu = elsewhere.cpu();
    cpu.regs.esp -= 4;
    elsewhere.set_cpu(cpu);
    assert_eq!(thaw(&mut elsewhere, &kept.host, with_ram(&kept)), None);
}

#[test]
fn a_recording_holds_none_of_the_exes_own_bytes() {
    let mut m = machine();
    m.step().unwrap();
    wr_bytes(m.core_mut(), 0x40_3300, b"changed");
    let fresh = Fresh::new(&std::fs::read(&m.core().exe).unwrap()).unwrap();
    let of_image = |v: &[(u32, Vec<u8>)]| v.iter().filter(|p| p.0 < 0x180_0000).map(|p| p.1.len()).sum::<usize>();
    let all = freeze(&mut m, 0).ram;
    let changed: Vec<_> = all.iter().cloned().flat_map(|p| fresh.changed(p)).collect();
    assert_eq!(of_image(&changed), PAGE, "only the page that changed");
    assert!(of_image(&all) > PAGE);
}

#[test]
fn a_check_sees_our_own_data_too() {
    let mut m = machine();
    m.step().unwrap();
    let before = super::super::hashes(m.core_mut());
    m.core_mut().bridge.extra_mut().rally.push(Rally { building: 1, clan: 0, target: Target::Tile(3) });
    let after = super::super::hashes(m.core_mut());
    assert!(before.state != after.state && before.screen == after.screen);
}
